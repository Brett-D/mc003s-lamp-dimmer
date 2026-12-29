pub const D: u32 = 2;
pub const C: u32 = 3;
pub const M: u32 = 4;

pub trait Pins {
    fn line(&mut self, pin: u32, high: bool);
    fn delay(&mut self, us: u32);
    fn data_input(&mut self);
    fn data_output(&mut self);
    fn data(&mut self) -> bool;
    fn atomic<F: FnOnce(&mut Self)>(&mut self, f: F)
    where
        Self: Sized,
    {
        f(self);
    }

    fn bits(&mut self, value: u32, width: u8) {
        for i in 0..width {
            self.line(D, (value >> (width - 1 - i)) & 1 != 0);
            self.delay(3);
            self.line(C, true);
            self.delay(3);
            self.line(C, false);
            self.delay(3);
        }
    }

    fn command(&mut self, value: u32) {
        self.line(C, false);
        self.line(D, false);
        self.delay(3);
        self.line(M, true);
        self.bits(value, 8);
        self.line(M, false);
        self.delay(3);
    }

    fn set_address(&mut self, address: u16) {
        self.command(0x0b);
        self.bits(u32::from(address), 11);
        self.delay(3);
    }

    fn advance(&mut self) {
        self.command(0x06);
        self.line(C, true);
        self.delay(1);
        self.line(C, false);
    }

    fn read_word(&mut self) -> u16 {
        self.command(0x09);
        self.data_input();
        self.delay(10);
        let mut value = 0;
        for _ in 0..14 {
            self.delay(3);
            self.line(C, true);
            self.delay(3);
            self.line(C, false);
            self.delay(4);
            value = (value << 1) | u16::from(self.data());
        }
        self.data_output();
        value
    }
}

pub fn enter_flash<P: Pins>(p: &mut P) {
    p.line(D, false);
    p.line(C, false);
    p.line(M, false);
    p.delay(125);
    for _ in 0..60 {
        p.line(D, false);
        p.line(C, false);
        p.delay(3);
        p.line(M, true);
        p.bits(0x0906050f, 32);
        p.line(M, false);
        p.delay(10);
    }
    p.command(0x0f);
    p.set_address(0);
    p.delay(1000);
}

pub fn enter_eeprom<P: Pins>(p: &mut P) {
    p.line(D, false);
    p.line(C, false);
    p.line(M, false);
    p.delay(125);
    for _ in 0..20 {
        p.line(D, false);
        p.line(C, false);
        p.delay(3);
        p.line(M, true);
        p.bits(0x090f0506, 32);
        p.bits(0, 4);
        p.line(M, false);
        p.delay(10);
    }
    p.set_address(0);
    p.command(0x0f);
}

pub fn load_trim<P: Pins>(p: &mut P, trim: u16) {
    p.command(0x05);
    p.bits(u32::from(crate::protocol::parameter(trim)), 14);
    p.command(0x01);
}

pub fn skip8<P: Pins>(p: &mut P) {
    for _ in 0..8 {
        p.command(0x06);
        p.command(0x00);
    }
}

pub fn eeprom_setup<P: Pins>(p: &mut P, trim: u16) {
    load_trim(p, trim);
    skip8(p);
    p.set_address(0);
}

pub fn erase_prepare<P: Pins>(p: &mut P, whole: bool) {
    if whole {
        p.command(0x0c);
    }
    p.command(0x0e);
    p.delay(10);
}

pub fn rom_erase_prepare<P: Pins>(p: &mut P) {
    skip8(p);
    p.set_address(0);
    erase_prepare(p, true);
}

pub fn erase_pulse<P: Pins>(p: &mut P) {
    p.line(C, false);
    p.line(D, false);
    p.line(M, false);
    p.atomic(|p| {
        p.line(M, true);
        p.line(D, true);
        p.delay(10);
        p.line(D, false);
        p.line(M, false);
    });
}

pub fn erase_finish<P: Pins>(p: &mut P) {
    p.delay(4000);
    p.command(0x0f);
    p.command(0x00);
}

pub fn program_word<P: Pins>(p: &mut P, word: u16) {
    p.command(0x05);
    p.bits(u32::from(word), 14);
}

pub fn program_pulse<P: Pins>(p: &mut P, wait: u32) {
    p.line(C, false);
    p.line(D, false);
    p.line(M, false);
    p.delay(3);
    p.atomic(|p| {
        p.line(M, true);
        p.line(D, true);
        p.delay(5);
        p.line(D, false);
        p.line(M, false);
        p.delay(2);
        p.line(M, true);
        p.line(D, true);
        p.delay(5);
        p.line(M, false);
        p.delay(wait);
        p.line(D, false);
    });
}

pub fn program_finish<P: Pins>(p: &mut P) {
    p.delay(2);
    p.advance();
    p.command(0x00);
}

pub fn read_config<P: Pins>(p: &mut P) -> [u16; 8] {
    p.command(0x07);
    p.command(0x00);
    let mut out = [0; 8];
    for v in &mut out {
        *v = p.read_word();
        p.command(0x06);
        p.command(0x00);
    }
    out
}

pub fn read_info<P: Pins>(p: &mut P, trim: u16) -> [u16; 16] {
    load_trim(p, trim);
    p.command(0x0d);
    p.command(0x07);
    p.command(0x00);
    skip8(p);
    p.command(0x07);
    p.set_address(0);
    for _ in 0..8 {
        p.command(0x07);
        p.command(0x0f);
        p.advance();
    }
    p.set_address(0x68);
    let mut out = [0; 16];
    for v in &mut out {
        p.command(0x07);
        *v = p.read_word();
        p.command(0x0f);
        p.advance();
    }
    out
}

pub fn rom_setup<P: Pins>(p: &mut P, addr: u16) {
    p.command(0x07);
    for _ in 0..8 {
        p.command(0x06);
    }
    p.command(0x0f);
    p.command(0x07);
    p.set_address(addr);
    p.command(0x07);
}

pub fn read_rom<P: Pins>(
    p: &mut P,
    out: &mut [u16; 2048],
    ascending: bool,
    mut check: impl FnMut() -> bool,
) -> bool {
    for index in 0..2048 {
        let addr = if ascending { index } else { 2047 - index };
        if !check() {
            return false;
        }
        rom_setup(p, addr as u16);
        out[addr] = p.read_word();
    }
    check()
}

pub fn read_eeprom<P: Pins>(
    p: &mut P,
    trim: u16,
    mut check: impl FnMut() -> bool,
) -> Option<[u8; 128]> {
    eeprom_setup(p, trim);
    p.command(0x07);
    p.command(0x00);
    let mut out = [0; 128];
    for b in &mut out {
        if !check() {
            return None;
        }
        let v = p.read_word();
        if v > 0xff {
            return None;
        }
        *b = v as u8;
        p.advance();
        p.command(0x00);
    }
    if check() {
        Some(out)
    } else {
        None
    }
}

pub fn write_info<P: Pins>(
    p: &mut P,
    trim: u16,
    row: &[u16; 16],
    mut pulse: impl FnMut(&mut P) -> bool,
) -> bool {
    load_trim(p, trim);
    p.set_address(0);
    p.command(0x0d);
    p.command(0x00);
    skip8(p);
    p.set_address(0);
    for _ in 0..8 {
        p.command(0x0f);
        p.command(0x00);
        p.advance();
        p.command(0x00);
    }
    p.set_address(0x68);
    for &w in row {
        program_word(p, w);
        if !pulse(p) {
            return false;
        }
        p.command(0x0f);
        p.command(0x00);
        p.advance();
        p.command(0x00);
    }
    true
}

pub fn write_config<P: Pins>(
    p: &mut P,
    cfg: &[u16; 8],
    mut pulse: impl FnMut(&mut P) -> bool,
) -> bool {
    for &w in cfg {
        program_word(p, w);
        if !pulse(p) {
            return false;
        }
        p.command(0x06);
        p.command(0x00);
    }
    true
}

pub fn write_rom<P: Pins>(
    p: &mut P,
    cfg: &[u16; 8],
    rom: &[u16; 2048],
    mut pulse: impl FnMut(&mut P) -> bool,
) -> bool {
    if !write_config(p, cfg, &mut pulse) {
        return false;
    }
    for &w in rom {
        if w == 0 {
            p.command(0x05);
        } else {
            for _ in 0..2 {
                program_word(p, w);
                if !pulse(p) {
                    return false;
                }
            }
        }
        p.advance();
        p.command(0x00);
    }
    p.set_address(0x7ff);
    p.command(0x05);
    for _ in 0..2 {
        program_word(p, rom[2047]);
        if !pulse(p) {
            return false;
        }
    }
    true
}

pub fn write_eeprom<P: Pins>(
    p: &mut P,
    data: &[u8; 128],
    mut pulse: impl FnMut(&mut P) -> bool,
) -> bool {
    for &b in data {
        program_word(p, u16::from(b));
        if !pulse(p) {
            return false;
        }
        program_finish(p);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;
    #[derive(Default)]
    struct Mock {
        d: bool,
        c: bool,
        m: bool,
        commands: Vec<u8>,
        bits: Vec<bool>,
        events: Vec<(u32, bool, u32)>,
    }
    impl Pins for Mock {
        fn line(&mut self, pin: u32, high: bool) {
            if pin == M && self.m && !high && self.bits.len() == 8 {
                self.commands
                    .push(self.bits.iter().fold(0, |v, b| (v << 1) | u8::from(*b)));
            }
            if pin == M && self.m != high {
                self.bits.clear();
            }
            if pin == C && !self.c && high && self.m {
                self.bits.push(self.d);
            }
            if pin == D {
                self.d = high;
            }
            if pin == C {
                self.c = high;
            }
            if pin == M {
                self.m = high;
            }
            self.events.push((pin, high, 0));
        }
        fn delay(&mut self, us: u32) {
            self.events.push((99, false, us));
        }
        fn data_input(&mut self) {}
        fn data_output(&mut self) {}
        fn data(&mut self) -> bool {
            false
        }
    }
    #[test]
    fn page_and_rom_erase_are_distinct() {
        let mut p = Mock::default();
        p.set_address(0);
        erase_prepare(&mut p, false);
        assert_eq!(p.commands, [0x0b, 0x0e]);
        let mut p = Mock::default();
        p.set_address(0);
        rom_erase_prepare(&mut p);
        assert_eq!(
            p.commands,
            [
                0x0b, 0x06, 0, 0x06, 0, 0x06, 0, 0x06, 0, 0x06, 0, 0x06, 0, 0x06, 0, 0x06, 0, 0x0b,
                0x0c, 0x0e
            ]
        );
    }
    #[test]
    fn eeprom_uses_eight_skips_and_program_waits_are_distinct() {
        let mut p = Mock::default();
        eeprom_setup(&mut p, 0);
        assert_eq!(
            p.commands,
            [5, 1, 6, 0, 6, 0, 6, 0, 6, 0, 6, 0, 6, 0, 6, 0, 6, 0, 0x0b]
        );
        let mut p = Mock::default();
        program_pulse(&mut p, 25);
        assert!(p.events.contains(&(99, false, 25)));
        assert!(!p.events.contains(&(99, false, 15)));
        let mut p = Mock::default();
        program_pulse(&mut p, 15);
        assert!(p.events.contains(&(99, false, 15)));
    }
    #[test]
    fn rom_addresses_are_explicit_in_both_orders() {
        for ascending in [true, false] {
            let mut p = Mock::default();
            let mut words = [0; 2048];
            assert!(read_rom(&mut p, &mut words, ascending, || true));
            assert_eq!(p.commands.len(), 2048 * 14);
            assert_eq!(p.commands[0], 7);
            assert_eq!(p.commands[11], 0x0b);
        }
    }
}
