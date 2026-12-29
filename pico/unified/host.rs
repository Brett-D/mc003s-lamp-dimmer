#[path = "protocol.rs"] mod protocol;
#[path = "sequence.rs"] mod sequence;
#[path = "image.rs"] mod image;
#[path = "job.rs"] mod job;
#[path = "operations.rs"] mod operations;
#[path = "reader.rs"] mod reader;

use std::{env, fs::File, io::{BufWriter, Write}, path::Path};
use sequence::Pins;

struct Recorder {
    us: u64, phase: &'static str, lines: [bool; 5], response: Vec<u16>, index: usize, bit: u8,
    rows: Vec<(u64, &'static str, &'static str, u8, &'static str)>,
}
impl Recorder {
    fn new() -> Self { Self { us: 0, phase: "", lines: [false; 5], response: Vec::new(), index: 0, bit: 0, rows: Vec::new() } }
    fn phase(&mut self, phase: &'static str) { self.phase = phase; self.event("PHASE"); }
    fn event(&mut self, event: &'static str) { self.rows.push((self.us, self.phase, "-", 0, event)); }
}
impl Pins for Recorder {
    fn line(&mut self, pin: u32, high: bool) {
        if self.lines[pin as usize] != high {
            self.lines[pin as usize] = high;
            let name = match pin { sequence::D => "SDA", sequence::C => "SCK", sequence::M => "MODEL", _ => "?" };
            self.rows.push((self.us, self.phase, name, u8::from(high), "EDGE"));
        }
    }
    fn delay(&mut self, us: u32) { self.us += u64::from(us); }
    fn data_input(&mut self) { self.event("DATA_IN"); self.bit = 0; }
    fn data_output(&mut self) { self.event("DATA_OUT"); self.index += 1; }
    fn data(&mut self) -> bool {
        let value = (self.response[self.index] >> (13 - self.bit)) & 1 != 0;
        self.line(sequence::D, value); self.bit += 1; value
    }
    fn atomic<F>(&mut self, f: F) where F: FnOnce(&mut Self) { self.event("IRQ_OFF"); f(self); self.event("IRQ_ON"); }
}

fn selected(path: &Path, sha: &str) -> [u16; 2048] {
    let data = std::fs::read(path).unwrap();
    let mut expected = [0; 32];
    for (i, b) in expected.iter_mut().enumerate() { *b = u8::from_str_radix(&sha[i * 2..i * 2 + 2], 16).unwrap(); }
    image::selected(&data, &expected, &image::stock().unwrap()).unwrap()
}

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() != 3 { panic!("usage: host selected-image.bin SHA-256 trace.csv"); }
    let rom = selected(Path::new(&args[0]), &args[1]);
    let trim = protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG);
    let mut r = Recorder::new();
    r.phase("ERASE");
    sequence::enter_flash(&mut r);
    sequence::load_trim(&mut r, trim);
    r.set_address(0);
    sequence::rom_erase_prepare(&mut r);
    r.event("ERASE_PULSE");
    sequence::erase_pulse(&mut r);
    sequence::erase_finish(&mut r);
    r.phase("CONFIG-RESTORE-COMBINED");
    sequence::enter_flash(&mut r);
    assert!(sequence::write_config_rom(&mut r, trim, &protocol::RECEIVER_CONFIG, &rom, |r| { r.event("CONFIG_ROM_PULSE"); sequence::program_pulse_wait(r, 25); true }));
    r.phase("ROM-ONLY-CURSOR");
    sequence::enter_flash(&mut r);
    assert!(sequence::write_rom_only(&mut r, trim, &rom, |r| { r.event("ROM_PULSE"); sequence::program_pulse_wait(r, 25); true }));
    r.phase("INFO-RESTORE-1");
    sequence::enter_flash(&mut r);
    assert!(sequence::write_info(&mut r, trim, &protocol::INFO_ROW, |r| { r.event("INFO_PULSE"); sequence::program_pulse_wait(r, 25); true }));
    r.phase("INFO-RESTORE-2");
    sequence::enter_flash(&mut r);
    assert!(sequence::write_info(&mut r, trim, &protocol::INFO_ROW, |r| { r.event("INFO_PULSE"); sequence::program_pulse_wait(r, 25); true }));
    let mut f = BufWriter::new(File::create(&args[2]).unwrap());
    writeln!(f, "phase,us,pin,level,event").unwrap();
    for (us, phase, pin, level, event) in r.rows { writeln!(f, "{phase},{us},{pin},{level},{event}").unwrap(); }
    f.flush().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Mock {
        rom: [u16; 2048], cfg: [u16; 8], info: [u16; 16], eeprom: [u16; 128],
        erase_config: bool, erase_info: bool, post_corrupt_cfg: bool, post_corrupt_info: bool, fail_info_restore: bool, fail_rom: bool, corrupt_eeprom: bool,
        config_reads: usize, eeprom_reads: usize, second_config_mismatch: bool, second_eeprom_mismatch: bool, erase_noop: bool,
        rom_reads: usize, second_rom: Option<[u16; 2048]>,
    }
    impl Mock {
        fn new(rom: [u16; 2048]) -> Self { Self { rom, cfg: protocol::RECEIVER_CONFIG, info: protocol::INFO_ROW, eeprom: core::array::from_fn(|i| u16::from(protocol::EEPROM_SOURCE[i])), erase_config: false, erase_info: false, post_corrupt_cfg: false, post_corrupt_info: false, fail_info_restore: false, fail_rom: false, corrupt_eeprom: false, config_reads: 0, eeprom_reads: 0, second_config_mismatch: false, second_eeprom_mismatch: false, erase_noop: false, rom_reads: 0, second_rom: None } }
    }
    impl job::Device for Mock {
        fn id(&mut self, _: u16, _: &mut job::State) -> Result<u16, &'static str> { Ok(0x3f1a) }
        fn config(&mut self, _: u16, _: &mut job::State) -> Result<[u16; 8], &'static str> {
            self.config_reads += 1;
            if self.second_config_mismatch && self.config_reads == 2 { return Ok([0; 8]); }
            Ok(self.cfg)
        }
        fn info(&mut self, _: u16, _: &mut job::State) -> Result<[u16; 16], &'static str> { Ok(self.info) }
        fn eeprom(&mut self, _: u16, _: &mut job::State) -> Result<[u16; 128], &'static str> {
            self.eeprom_reads += 1;
            if self.second_eeprom_mismatch && self.eeprom_reads == 2 { let mut v = self.eeprom; v[0] ^= 1; return Ok(v); }
            if self.corrupt_eeprom { self.eeprom[0] ^= 1; self.corrupt_eeprom = false; }
            Ok(self.eeprom)
        }
        fn rom(&mut self, _: u16, _: &mut job::State, out: &mut [u16; 2048]) -> Result<(), &'static str> {
            self.rom_reads += 1;
            *out = if self.rom_reads == 2 { self.second_rom.unwrap_or(self.rom) } else { self.rom };
            Ok(())
        }
        fn erase(&mut self, _: u16, s: &mut job::State) -> Result<(), &'static str> {
            assert!(s.pulse(3200, 3200)); if !self.erase_noop { self.rom = [0; 2048]; }
            if self.erase_config { self.cfg = [0; 8]; }
            if self.erase_info { self.info = [0; 16]; }
            if self.post_corrupt_cfg { self.cfg[0] = 0x2000; }
            if self.post_corrupt_info { self.info[0] = 0x2000; }
            Ok(())
        }
        fn restore_info(&mut self, _: u16, s: &mut job::State) -> Result<(), &'static str> {
            for _ in 0..32 { assert!(s.pulse(3200, 3200)); }
            if !self.fail_info_restore { self.info = protocol::INFO_ROW; }
            Ok(())
        }
        fn program(&mut self, _: u16, s: &mut job::State, selected: &[u16; 2048], restore_config: bool) -> Result<(), &'static str> {
            if restore_config { self.cfg = protocol::RECEIVER_CONFIG; for _ in 0..8 { assert!(s.pulse(3200, 3200)); } }
            for _ in 0..(selected.iter().filter(|&&v| v != 0).count() * 2 + 2) { assert!(s.pulse(3200, 3200)); }
            self.rom = *selected;
            if self.fail_rom { self.rom[7] ^= 1; }
            Ok(())
        }
    }

    fn stock() -> [u16; 2048] { image::stock().unwrap() }
    fn known_prior() -> [u16; 2048] {
        let mut raw = stock(); raw[0x232] = 0x1234; raw
    }
    #[test] fn reader_tolerance_only_word1_bit0() {
        let mut cfg = protocol::RECEIVER_CONFIG;
        let mut expected = cfg; expected[1] ^= 1;
        assert_ne!(cfg, expected);
        assert!(operations::receiver_config_for_read(&cfg, &protocol::RECEIVER_CONFIG));
        cfg[1] ^= 1; assert_eq!(cfg, expected); assert!(operations::receiver_config_for_read(&cfg, &protocol::RECEIVER_CONFIG));
        cfg[1] ^= 3; assert_ne!(cfg, expected); assert!(!operations::receiver_config_for_read(&cfg, &protocol::RECEIVER_CONFIG));
    }
    fn candidate() -> [u16; 2048] {
        let mut r = stock(); r[0x232] = 0x1e4e; r[0x3d2] = 0x1e4e; r[0x3dd] = 0x1e4e; r[0x3e2] = 0x1e4e; r[0x605] = 0x1e4e;
        r[0x64e] = 1; r[0x738] = 1; r[2047] = 1; r
    }
    fn run(d: &mut Mock, c: &[u16; 2048]) -> (Result<(), &'static str>, job::State) {
        let mut s = job::State::new(); s.rom_valid = true;
        let result = job::run(d, &stock(), c, &image::hash(c), None, &mut [0; 2048], &mut s);
        (result, s)
    }
    #[test] fn intact_config_is_not_rewritten() {
        let c = candidate(); let mut d = Mock::new(stock()); let (r,s) = run(&mut d, &c);
        assert_eq!(r, Ok(())); assert_eq!(s.count, 1 + 2 * c.iter().filter(|&&v| v != 0).count() + 2);
        assert_eq!(d.cfg, protocol::RECEIVER_CONFIG); assert_eq!(d.info, protocol::INFO_ROW);
    }
    #[test] fn blank_config_is_restored_exactly() {
        let c = candidate(); let mut d = Mock::new(stock()); d.erase_config = true; let (r,s) = run(&mut d, &c);
        assert_eq!(r, Ok(())); assert_eq!(s.count, 1 + 8 + 2 * c.iter().filter(|&&v| v != 0).count() + 2);
        assert_eq!(d.cfg, protocol::RECEIVER_CONFIG);
    }
    #[test] fn info_is_restored_twice_only_when_needed() {
        let c = candidate(); let mut d = Mock::new(stock()); d.erase_info = true; d.erase_config = true;
        let (r,s) = run(&mut d, &c); assert_eq!(r, Ok(())); assert_eq!(s.count, 1 + 32 + 8 + 2 * c.iter().filter(|&&v| v != 0).count() + 2);
        assert_eq!(d.info, protocol::INFO_ROW);
    }
    #[test] fn bad_post_config_or_info_aborts_before_program() {
        let c = candidate();
        for cfg in [false, true] {
            let mut d = Mock::new(stock()); if cfg { d.post_corrupt_cfg = true; } else { d.post_corrupt_info = true; }
            let (r,s) = run(&mut d, &c); assert!(r.is_err()); assert_eq!(s.count, 1);
        }
    }
    #[test] fn selected_and_blank_are_safe_resume_states() {
        let c = candidate(); let mut d = Mock::new(c); let (r,s) = run(&mut d, &c);
        assert_eq!(r, Ok(())); assert_eq!(s.count, 0);
        let mut d = Mock::new([0; 2048]); let (r,s) = run(&mut d, &c);
        assert_eq!(r, Ok(())); assert_eq!(s.count, 2 * c.iter().filter(|&&v| v != 0).count() + 2);
    }
    #[test] fn mismatch_before_destructive_and_after_program_aborts() {
        let c = candidate(); let mut d = Mock::new(stock()); d.eeprom[0] ^= 1; let (r,s) = run(&mut d, &c);
        assert!(r.is_err()); assert_eq!(s.count, 0);
        let mut d = Mock::new(stock()); d.fail_rom = true; let (r,_) = run(&mut d, &c); assert!(r.is_err());
        let mut d = Mock::new(stock()); d.fail_info_restore = true; d.erase_info = true; let (r,s) = run(&mut d, &c);
        assert!(r.is_err()); assert_eq!(s.count, 33);
    }
    #[test] fn no_retry_for_unrecognized_rom() {
        let c = candidate(); let mut bad = stock(); bad[100] ^= 1;
        let mut d = Mock::new(bad); let (r,s) = run(&mut d, &c); assert!(r.is_err()); assert_eq!(s.count, 0);
    }
    #[test] fn explicitly_trusted_current_rom_and_stock_rollback() {
        let mut prior = candidate();
        let prior_hash = image::hash(&prior);
        let mut target = candidate(); target[0x64e] = 2;
        let mut s = job::State::new(); s.rom_valid = true;
        let mut d = Mock::new(prior);
        assert_eq!(job::classify(&prior, &stock(), &target, None), 4);
        assert_eq!(job::classify(&prior, &stock(), &target, Some(&prior_hash)), 5);
        assert_eq!(job::run(&mut d, &stock(), &target, &image::hash(&target), Some(&prior_hash), &mut [0; 2048], &mut s), Ok(()));
        assert_eq!(s.count, 1 + 2 * target.iter().filter(|&&v| v != 0).count() + 2);
        assert_eq!(d.rom, target);
        assert_eq!(d.cfg, protocol::RECEIVER_CONFIG);
        assert_eq!(d.info, protocol::INFO_ROW);
        let stock = stock();
        assert_eq!(image::selected(image::STOCK, &image::hash(&stock), &stock), Ok(stock));
        assert_eq!(job::classify(&stock, &stock, &stock, None), 2);
        let mut s = job::State::new(); s.rom_valid = true;
        let mut d = Mock::new(prior);
        assert_eq!(job::run(&mut d, &stock, &stock, &image::hash(&stock), Some(&prior_hash), &mut [0; 2048], &mut s), Ok(()));
        assert_eq!(d.rom, stock);
        assert_eq!(s.count, 1 + 2 * stock.iter().filter(|&&v| v != 0).count() + 2);
        prior[0x64e] ^= 1;
        assert_eq!(job::classify(&prior, &stock, &target, Some(&prior_hash)), 4);
    }
    #[test] fn two_trusted_prior_hashes_cannot_change_between_preflight_reads() {
        let first = candidate(); let first_hash = image::hash(&first);
        let second = known_prior();
        assert_eq!(job::classify(&first, &stock(), &stock(), Some(&first_hash)), 5);
        assert_eq!(job::classify(&second, &stock(), &stock(), Some(&first_hash)), 4);
        let mut d = Mock::new(first); d.second_rom = Some(second);
        let mut s = job::State::new(); s.rom_valid = true;
        assert!(job::run(&mut d, &stock(), &stock(), &image::hash(&stock()), Some(&first_hash), &mut [0; 2048], &mut s).is_err());
        assert_eq!(s.count, 0);
    }
    #[test] fn exact_current_rom_is_default_trusted_for_next_and_stock() {
        let prior = known_prior();
        assert_eq!(job::classify(&prior, &stock(), &stock(), None), 4);
        let mut next = candidate();
        let mut s = job::State::new(); s.rom_valid = true;
        let mut d = Mock::new(prior);
        assert_eq!(job::run(&mut d, &stock(), &next, &image::hash(&next), Some(&image::hash(&prior)), &mut [0; 2048], &mut s), Ok(()));
        assert_eq!(s.count, 1 + 2 * next.iter().filter(|&&v| v != 0).count() + 2);
        let mut s = job::State::new(); s.rom_valid = true;
        let mut d = Mock::new(prior);
        let stock = stock();
        assert_eq!(job::run(&mut d, &stock, &stock, &image::hash(&stock), Some(&image::hash(&prior)), &mut [0; 2048], &mut s), Ok(()));
        assert_eq!(s.count, 1 + 2 * stock.iter().filter(|&&v| v != 0).count() + 2);
        next[0x64e] ^= 1;
        assert_eq!(job::classify(&next, &stock, &stock, None), 4);
    }
    #[test] fn second_preflight_mismatch_and_unchanged_erase_abort() {
        let c = candidate();
        let mut d = Mock::new(stock()); d.second_config_mismatch = true; let (r,s) = run(&mut d, &c); assert!(r.is_err()); assert_eq!(s.count, 0);
        let mut d = Mock::new(stock()); d.second_eeprom_mismatch = true; let (r,s) = run(&mut d, &c); assert!(r.is_err()); assert_eq!(s.count, 0);
        let mut d = Mock::new(stock()); d.erase_noop = true; let (r,s) = run(&mut d, &c); assert!(r.is_err()); assert_eq!(s.count, 1);
    }
    #[test] fn explicit_typed_token_only() {
        let mut p = protocol::FlashArmParser::new();
        for (i,b) in b"ARM-FLASH-FINISH".iter().enumerate() { assert_eq!(p.feed(*b), if i == 15 { Some(protocol::FlashArmCommand::Finish) } else { None }); }
        let token = b"ARM-SELECTED-ROM";
        for chunk in 1..=token.len() {
            let mut p = protocol::FlashArmParser::new(); let mut got = None;
            for part in token.chunks(chunk) { for &b in part { if let Some(v) = p.feed(b) { assert!(got.is_none()); got = Some(v); } } }
            assert_eq!(got, Some(protocol::FlashArmCommand::Selected));
        }
    }
    #[test] fn unified_reader_and_destructive_commands_are_explicit() {
        for b in [b"S".as_slice(), b"Q", b"G", b"I", b"C", b"L", b"E", b"R"] {
            assert!(operations::decode(b).is_none() || b == b"Q");
        }
        assert_eq!(operations::decode(b"EEPROM-READ"), Some(operations::Token::EepromRead));
        assert!(!operations::destructive(operations::Token::EepromRead));
        assert!(operations::destructive(operations::Token::EepromWrite));
        assert!(operations::destructive(operations::Token::RomWrite));
        assert_eq!(operations::hex(b"07FF"), Some(0x7ff));
        assert_eq!(operations::hex(b"4000"), Some(0x4000));
        assert_eq!(operations::hex(b"xyz"), None);
        assert_eq!(operations::hex(b"10000"), None);
        assert_eq!(operations::decode(b"ARM-SELECTED-ROM"), None);
        assert_eq!(operations::decode(b"ARM-STOCK-ROLLBACK"), Some(operations::Token::Stock));
    }
    #[test] fn embedded_candidate_is_a_trusted_rollback_source() {
        let stock = stock();
        let current = candidate();
        let hash = image::hash(&current);
        assert_eq!(job::classify(&current, &stock, &stock, None), 4);
        assert_eq!(job::classify(&current, &stock, &stock, Some(&hash)), 5);
    }
    #[test] fn decoder_handles_config_g_and_full_lines() {
        let mut d = operations::Decoder::new();
        for b in b"CONFIG-READ" { assert!(d.feed(*b).is_none()); }
        assert_eq!(d.feed(b'\n'), Some(Ok(operations::Command { mode: operations::Mode::C, address: 0, word: 0 })));
        assert_eq!(d.feed(b'\r'), None);
        for b in b"ADDR 0123" { assert!(d.feed(*b).is_none()); }
        assert_eq!(d.feed(b'\n'), Some(Ok(operations::Command { mode: operations::Mode::Addr, address: 0x123, word: 0 })));
        for _ in 0..65 { assert!(d.feed(b'X').is_none()); }
        assert_eq!(d.feed(b'\n'), Some(Err("STOP - command too long")));
    }
}
