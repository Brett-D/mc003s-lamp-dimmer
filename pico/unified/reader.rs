use crate::protocol;
use crate::sequence::{Pins, C, D, M};

pub type Result<T> = core::result::Result<T, &'static str>;

pub trait ProbePins: Pins { fn sample_pads(&mut self) -> u16; }

#[derive(Default)]
pub struct KeyProbe { pub samples: u16, pub expected: u16, pub actual: u16 }
impl KeyProbe {
    #[inline(always)]
    fn sample(&mut self, port: &mut impl ProbePins, expected: u16) -> Result<()> {
        let actual = port.sample_pads();
        self.samples += 1;
        if actual != expected { self.expected = expected; self.actual = actual; return Err("STOP - key GPIO readback mismatch"); }
        Ok(())
    }
    #[cfg_attr(feature = "unified", link_section = ".data")]
    #[inline(never)]
    pub fn keys(&mut self, port: &mut impl ProbePins) -> Result<()> {
        port.delay(125);
        self.sample(port, 0)?;
        for _ in 0..60 {
            port.line(D, false); port.line(C, false); port.delay(3); port.line(M, true);
            for bit in 0..32 {
                let data = protocol::bit(protocol::KEY, 32, bit);
                port.line(D, data); port.delay(3); self.sample(port, 4 | u16::from(data))?;
                port.line(C, true); port.delay(3); self.sample(port, 6 | u16::from(data))?;
                port.line(C, false); port.delay(3);
            }
            port.line(M, false); port.delay(10); self.sample(port, (protocol::KEY & 1) as u16)?;
        }
        Ok(())
    }
}

pub trait Port {
    fn mv(&mut self) -> u16;
    fn hold_low(&mut self);
    fn pins(&mut self) -> u16;
    fn raise(&mut self, rise_us: &mut u16) -> bool;
    fn micros(&mut self) -> u32;
    fn enter(&mut self, flash: bool) -> Result<()>;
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
        let result = port.enter(flash);
        self.entry[3] = port.micros().wrapping_sub(start).min(u16::MAX as u32) as u16;
        self.entry[4] = port.mv();
        if !protocol::rail_on(self.entry[4]) { return Err("STOP - reader supply lost at entry"); }
        result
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
        fn enter(&mut self, flash: bool) -> Result<()> { self.events.push(if flash { "flash" } else { "eeprom" }); self.elapsed = self.elapsed.wrapping_add(19_350); Ok(()) }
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
    struct Probe { pins: u16, fail: Option<u16>, samples: u16 }
    impl Pins for Probe {
        fn line(&mut self, p: u32, high: bool) { let b = 1 << (p - D); if high { self.pins |= b; } else { self.pins &= !b; } }
        fn delay(&mut self, _: u32) {}
        fn data_input(&mut self) {}
        fn data_output(&mut self) {}
        fn data(&mut self) -> bool { false }
    }
    impl ProbePins for Probe {
        fn sample_pads(&mut self) -> u16 { self.samples += 1; if self.fail == Some(self.samples) { self.pins ^ 1 } else { self.pins } }
    }
    #[test] fn key_probe_logs_first_mismatch_without_extra_edges() {
        let mut port = Probe { pins: 0, fail: None, samples: 0 };
        let mut probe = KeyProbe::default(); probe.keys(&mut port).unwrap();
        assert_eq!(probe.samples, 0x0f3d); assert_eq!(port.samples, 0x0f3d);
        let mut port = Probe { pins: 0, fail: Some(2), samples: 0 };
        let mut probe = KeyProbe::default(); assert!(probe.keys(&mut port).is_err());
        assert_eq!(probe.samples, 2); assert_eq!(probe.expected ^ probe.actual, 1);
    }
}
