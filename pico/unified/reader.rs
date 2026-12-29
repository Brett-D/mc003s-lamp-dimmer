use crate::protocol;

pub type Result<T> = core::result::Result<T, &'static str>;

pub trait Port {
    fn mv(&mut self) -> u16;
    fn hold_low(&mut self);
    fn pins(&mut self) -> u16;
    fn raise(&mut self, rise_us: &mut u16) -> bool;
    fn micros(&mut self) -> u32;
    fn enter(&mut self, flash: bool);
    fn discharge(&mut self) -> Option<(u16, u16)>;
    fn quiet(&mut self);
}

#[derive(Clone, Copy)]
pub struct Phase { pub rail: [u16; 3], pub entry: [u16; 5] }
impl Phase {
    pub const EMPTY: Self = Self { rail: [u16::MAX; 3], entry: [u16::MAX; 5] };

    #[cfg_attr(feature = "unified", link_section = ".data")]
    #[inline(never)]
    pub fn start(&mut self, port: &mut impl Port, flash: bool) -> Result<()> {
        self.rail[0] = port.mv();
        if self.rail[0] >= 100 { return Err("STOP - reader rail not off"); }
        port.hold_low();
        self.entry[1] = port.pins();
        if self.entry[1] != 0 { return Err("STOP - programming lines not low before power"); }
        let raised = port.raise(&mut self.entry[0]);
        self.rail[1] = port.mv();
        if !raised || !protocol::rail_on(self.rail[1]) { return Err("STOP - reader supply did not stabilize"); }
        self.entry[2] = port.pins();
        if self.entry[2] != 0 { return Err("STOP - programming lines not low at entry"); }
        let start = port.micros();
        port.enter(flash);
        self.entry[3] = port.micros().wrapping_sub(start).min(u16::MAX as u32) as u16;
        self.entry[4] = port.mv();
        if !protocol::rail_on(self.entry[4]) { return Err("STOP - reader supply lost at entry"); }
        Ok(())
    }

    pub fn read<T>(&mut self, port: &mut impl Port, flash: bool, read: impl FnOnce() -> Result<T>) -> Result<T> {
        *self = Self::EMPTY;
        let result = match self.start(port, flash) {
            Ok(()) => read(),
            Err(msg) if self.entry[1] != 0 => { port.quiet(); return Err(msg); }
            Err(msg) => Err(msg),
        };
        self.rail[2] = port.discharge().ok_or("STOP - reader discharge failed")?.1;
        if self.rail[2] >= 100 { return Err("STOP - reader rail still powered"); }
        result
    }
}

pub fn check_id(id: u16) -> Result<()> {
    match id { 0x3f1a => Ok(()), 0x3fff => Err("STOP - all-high ID; no receiver response"), 0 => Err("STOP - all-low ID; no receiver response"), _ => Err("STOP - unexpected receiver ID") }
}

pub fn check_rom(data: &[u16; 2048]) -> Result<()> {
    if data.iter().all(|&v| v == 0x3fff) { Err("STOP - all-high ROM; no receiver response") } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake { supply: std::vec::IntoIter<u16>, pins: std::vec::IntoIter<u16>, events: Vec<&'static str>, elapsed: u32 }
    impl Fake {
        fn new() -> Self { Self { supply: vec![21, 3210, 3170].into_iter(), pins: vec![0, 0].into_iter(), events: Vec::new(), elapsed: u32::MAX - 500 } }
    }
    impl Port for Fake {
        fn mv(&mut self) -> u16 { self.events.push("sample"); self.supply.next().unwrap() }
        fn hold_low(&mut self) { self.events.push("low"); }
        fn pins(&mut self) -> u16 { self.events.push("pins"); self.pins.next().unwrap() }
        fn raise(&mut self, rise: &mut u16) -> bool { self.events.push("power"); *rise = 392; true }
        fn micros(&mut self) -> u32 { self.elapsed }
        fn enter(&mut self, flash: bool) { self.events.push(if flash { "flash" } else { "eeprom" }); self.elapsed = self.elapsed.wrapping_add(19_350); }
        fn discharge(&mut self) -> Option<(u16, u16)> { self.events.push("off"); Some((10_300, 18)) }
        fn quiet(&mut self) { self.events.push("quiet"); }
    }
    #[test] fn owns_lines_and_captures_timer_wrap() {
        for flash in [true, false] {
            let mut port = Fake::new(); let mut phase = Phase::EMPTY;
            phase.read(&mut port, flash, || check_id(0x3f1a)).unwrap();
            assert_eq!(port.events, ["sample", "low", "pins", "power", "sample", "pins", if flash { "flash" } else { "eeprom" }, "sample", "off"]);
            assert_eq!(phase.rail, [21, 3210, 18]); assert_eq!(phase.entry, [392, 0, 0, 19_350, 3170]);
        }
    }
    #[test] fn refuses_contention_and_all_high() {
        for (mv, pins, powered) in [(100, [0, 0], false), (0, [1, 0], false), (0, [0, 4], true)] {
            let mut port = Fake::new(); port.supply = vec![mv, 3200].into_iter(); port.pins = Vec::from(pins).into_iter();
            let mut phase = Phase::EMPTY;
            assert!(phase.read::<()>(&mut port, true, || panic!("unexpected read")).is_err());
            assert_eq!(port.events.contains(&"power"), powered); assert!(!port.events.contains(&"flash"));
        }
        assert!(check_rom(&[0x3fff; 2048]).is_err()); assert!(check_rom(&[0; 2048]).is_ok());
    }
}
