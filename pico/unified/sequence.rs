pub const D: u32 = 2;
pub const C: u32 = 3;
pub const M: u32 = 4;

pub trait Pins {
    fn line(&mut self, pin: u32, high: bool);
    fn delay(&mut self, us: u32);
    fn data_input(&mut self);
    fn data_output(&mut self);
    fn data(&mut self) -> bool;
    fn atomic<F>(&mut self, f: F)
    where
        Self: Sized,
        F: FnOnce(&mut Self),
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

pub fn load_trim<P: Pins>(p: &mut P, trim: u16) {
    p.command(0x05);
    p.bits(u32::from(trim), 14);
    p.command(0x01);
}

pub fn eeprom_setup<P: Pins>(p: &mut P, trim: u16) {
    load_trim(p, trim);
    for _ in 0..8 {
        p.command(0x06);
        p.command(0x00);
    }
    p.set_address(0);
}

pub fn erase_prepare<P: Pins>(p: &mut P) {
    p.command(0x0c);
    p.command(0x0e);
    p.delay(10);
}

pub fn rom_erase_prepare<P: Pins>(p: &mut P) {
    for _ in 0..8 {
        p.command(0x06);
        p.command(0x00);
    }
    p.set_address(0);
    erase_prepare(p);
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

pub fn program_pulse<P: Pins>(p: &mut P) {
    program_pulse_wait(p, 15);
}

pub fn program_pulse_wait<P: Pins>(p: &mut P, wait: u32) {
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

pub fn write_all<P: Pins, F>(p: &mut P, data: &[u8; 128], mut pulse: F) -> bool
where
    F: FnMut(&mut P) -> bool,
{
    for &byte in data {
        program_word(p, u16::from(byte));
        let ok = pulse(p);
        program_finish(p);
        if !ok {
            return false;
        }
    }
    true
}

pub fn write_info<P: Pins, F>(p: &mut P, trim: u16, row: &[u16; 16], mut pulse: F) -> bool
where
    F: FnMut(&mut P) -> bool,
{
    load_trim(p, trim);
    p.set_address(0);
    p.command(0x0d);
    p.command(0x00);
    for _ in 0..8 {
        p.command(0x06);
        p.command(0x00);
    }
    p.set_address(0);
    for _ in 0..8 {
        p.command(0x0f);
        p.command(0x00);
        p.advance();
        p.command(0x00);
    }
    p.set_address(0x68);
    for &word in row {
        program_word(p, word);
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

pub fn write_config<P: Pins, F>(p: &mut P, cfg: &[u16; 8], mut pulse: F) -> bool
where
    F: FnMut(&mut P) -> bool,
{
    for &word in cfg {
        program_word(p, word);
        if !pulse(p) {
            return false;
        }
        p.command(0x06);
        p.command(0x00);
    }
    true
}

pub fn write_config_rom<P: Pins, F>(
    p: &mut P,
    trim: u16,
    cfg: &[u16; 8],
    rom: &[u16; 2048],
    mut pulse: F,
) -> bool
where
    F: FnMut(&mut P) -> bool,
{
    load_trim(p, trim);
    if !write_config(p, cfg, &mut pulse) {
        return false;
    }
    for &word in rom {
        if word == 0 {
            p.command(0x05);
        } else {
            for _ in 0..2 {
                program_word(p, word);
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

pub fn rom_program_entry<P: Pins>(p: &mut P, trim: u16) {
    load_trim(p, trim);
    for _ in 0..8 {
        p.command(0x06);
        p.command(0x00);
    }
    p.set_address(0);
}

pub fn write_rom_only<P: Pins, F>(
    p: &mut P,
    trim: u16,
    rom: &[u16; 2048],
    mut pulse: F,
) -> bool
where
    F: FnMut(&mut P) -> bool,
{
    rom_program_entry(p, trim);
    for &word in rom {
        if word == 0 {
            p.command(0x05);
        } else {
            for _ in 0..2 {
                program_word(p, word);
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

pub fn read_words<P: Pins>(p: &mut P, out: &mut [u16; 128]) {
    read_words_checked(p, out, |_| true);
}

pub fn read_words_checked<P: Pins, F>(p: &mut P, out: &mut [u16; 128], mut check: F) -> bool
where
    F: FnMut(&mut P) -> bool,
{
    p.command(0x07);
    p.command(0x00);
    for value in out {
        if !check(p) {
            return false;
        }
        *value = p.read_word();
        p.advance();
        p.command(0x00);
    }
    true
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

pub fn read_info<P: Pins>(p: &mut P, trim: u16, out: &mut [u16; 16]) {
    load_trim(p, trim);
    p.command(0x0d);
    p.command(0x07);
    p.command(0x00);
    for _ in 0..8 {
        p.command(0x06);
        p.command(0x00);
    }
    p.command(0x07);
    p.set_address(0);
    for _ in 0..8 {
        p.command(0x07);
        p.command(0x0f);
        p.advance();
    }
    p.set_address(0x68);
    for v in out {
        p.command(0x07);
        *v = p.read_word();
        p.command(0x0f);
        p.advance();
    }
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

pub fn read_rom<P: Pins, F>(p: &mut P, out: &mut [u16; 2048], mut check: F) -> bool
where
    F: FnMut(&mut P) -> bool,
{
    for addr in (0..2048).rev() {
        if !check(p) {
            return false;
        }
        rom_setup(p, addr as u16);
        out[addr] = p.read_word();
    }
    true
}
