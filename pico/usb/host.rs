#[path = "protocol.rs"] mod protocol;
#[path = "sequence.rs"] mod sequence;
#[path = "image.rs"] mod image;
#[path = "job.rs"] mod job;
#[path = "operations.rs"] mod operations;
#[path = "reader.rs"] mod reader;
#[path = "upload.rs"] mod upload;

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
    assert_eq!(sha.len(), 64);
    let mut expected = [0; 32];
    for (i, b) in expected.iter_mut().enumerate() { *b = u8::from_str_radix(&sha[i * 2..i * 2 + 2], 16).unwrap(); }
    image::selected(&data, &expected, &image::stock().unwrap()).unwrap()
}

// Feed the same complete frames as the firmware, with a deterministic test clock.
// There is no serial device or target code in this executable.
fn received() -> [u16; 2048] {
    use std::io::Read;
    let mut decoder = operations::Decoder::new();
    let mut transfer = upload::Upload::new();
    let mut words = [0; 2048];
    let mut armed = false;
    let mut offset = 0;
    for byte in std::io::stdin().lock().bytes() {
        let Some(line) = decoder.feed(byte.unwrap()) else { continue };
        assert!(!armed);
        match transfer.handle(line.unwrap(), 0x1234abcd, &mut words).unwrap() {
            upload::Reply::Ack(next) => { assert_eq!(next, offset); offset += 64; }
            upload::Reply::Staged(_, _) => assert_eq!(offset, 4160),
            upload::Reply::Armed(plan) => {
                assert_eq!(image::hash(&words), plan.target);
                armed = true;
            }
            _ => panic!("unexpected command in trace"),
        }
    }
    assert!(armed && !transfer.active());
    words
}

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() != 4 || args[0] != "--usb-frames" {
        panic!("usage: host --usb-frames selected-image.bin SHA-256 trace.csv < frames");
    }
    let rom = received();
    assert!(rom == selected(Path::new(&args[1]), &args[2]), "USB trace payload differs");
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
    let mut f = BufWriter::new(File::create(&args[3]).unwrap());
    writeln!(f, "phase,us,pin,level,event").unwrap();
    for (us, phase, pin, level, event) in r.rows { writeln!(f, "{phase},{us},{pin},{level},{event}").unwrap(); }
    f.flush().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SampledPins {
        trace: Recorder,
        fault_at: u16,
        mask: u16,
        samples: u16,
    }

    impl Pins for SampledPins {
        fn line(&mut self, pin: u32, high: bool) { self.trace.line(pin, high); }
        fn delay(&mut self, us: u32) { self.trace.delay(us); }
        fn data_input(&mut self) { panic!("not a key output") }
        fn data_output(&mut self) { panic!("not a key output") }
        fn data(&mut self) -> bool { panic!("not a key output") }
    }

    impl reader::ProbePins for SampledPins {
        fn sample_pads(&mut self) -> u16 {
            self.samples += 1;
            let pads = (u16::from(self.trace.lines[4]) << 2)
                | (u16::from(self.trace.lines[3]) << 1)
                | u16::from(self.trace.lines[2]);
            if self.samples == self.fault_at { pads ^ self.mask } else { pads }
        }
    }

    #[test]
    fn monitored_id_keys_preserve_the_reference_edges_and_delay_budget() {
        let mut port = SampledPins { trace: Recorder::new(), fault_at: 0, mask: 0, samples: 0 };
        let mut probe = reader::KeyProbe::default();
        probe.keys(&mut port).unwrap();
        assert_eq!((probe.samples, probe.expected, probe.actual), (3901, 0, 0));
        port.command(0x0f);
        port.set_address(0);
        port.delay(1000);
        let mut reference = Recorder::new();
        sequence::enter_flash(&mut reference);
        assert_eq!(port.trace.us, reference.us);
        assert_eq!(port.trace.rows, reference.rows);
    }

    #[test]
    fn monitored_id_reports_first_drive_disagreement_and_stops() {
        for (sample, mask, wanted) in [(1, 5, 0), (2, 1, 4), (3, 2, 6), (66, 4, 1),
                                       (67, 1, 4), (3901, 4, 1)] {
            let mut port = SampledPins { trace: Recorder::new(), fault_at: sample, mask, samples: 0 };
            let mut probe = reader::KeyProbe::default();
            assert!(probe.keys(&mut port).is_err());
            assert_eq!(port.samples, sample);
            assert_eq!((probe.samples, probe.expected, probe.actual), (sample, wanted, wanted ^ mask));
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Mock {
        changed_pass: usize,
        rom: [u16; 2048], cfg: [u16; 8], info: [u16; 16], eeprom: [u16; 128],
        erase_config: bool, erase_info: bool, post_corrupt_cfg: bool, post_corrupt_info: bool, fail_info_restore: bool, fail_rom: bool, corrupt_eeprom: bool,
        config_reads: usize, eeprom_reads: usize, second_config_mismatch: bool, second_eeprom_mismatch: bool, erase_noop: bool,
        rom_reads: usize, second_rom: Option<[u16; 2048]>,
    }
    impl Mock {
        fn new(rom: [u16; 2048]) -> Self { Self { rom, cfg: protocol::RECEIVER_CONFIG, info: protocol::INFO_ROW, eeprom: core::array::from_fn(|i| u16::from(protocol::EEPROM_SOURCE[i])), changed_pass: 0, erase_config: false, erase_info: false, post_corrupt_cfg: false, post_corrupt_info: false, fail_info_restore: false, fail_rom: false, corrupt_eeprom: false, config_reads: 0, eeprom_reads: 0, second_config_mismatch: false, second_eeprom_mismatch: false, erase_noop: false, rom_reads: 0, second_rom: None } }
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
            if self.eeprom_reads == self.changed_pass { self.eeprom[0x40] = 0xff; }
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
            for phase in [0x10, 0x11] {
                for kind in [job::ID, job::CFG, job::INFO, job::EEPROM, job::ROM] {
                    assert!(s.diagnostics.items[..s.diagnostics.len].iter().any(|e| e.phase == phase && e.kind == kind));
                }
            }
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

    fn preserve(device: &mut Mock, target: &[u16; 2048], state: &mut job::State) -> Result<(), &'static str> {
        state.rom_valid = true;
        job::program_image(device, &stock(), target, &image::hash(target), &[], &mut [0; 2048], state, job::EepromPolicy::Preserve0040)
    }

    fn observed() -> Mock {
        let mut device = Mock::new(known_prior());
        device.eeprom[0x40] = 0;
        device
    }

    #[test]
    fn explicit_preservation_keeps_every_byte_and_rechecks_after_programming() {
        let mut device = observed();
        let before = device;
        let mut s = job::State::new();
        let target = candidate();
        preserve(&mut device, &target, &mut s).unwrap();
        assert_eq!((device.eeprom_reads, s.step), (4, 5));
        assert_eq!(s.count, 3 + 2 * target.iter().filter(|&&v| v != 0).count());
        assert_eq!(device.eeprom, before.eeprom);
        assert_eq!(device.cfg, before.cfg);
        assert_eq!(device.info, before.info);
        assert_eq!(device.rom, target);
        let mut s = job::State::new();
        preserve(&mut device, &target, &mut s).unwrap();
        assert_eq!(s.count, 0);
        assert_eq!(device.eeprom, before.eeprom);
    }

    #[test]
    fn preserve_rejects_every_other_byte_change_and_unstable_reads_before_erase() {
        for i in 0..128 {
            let mut device = observed();
            device.eeprom[i] ^= 1;
            let mut s = job::State::new();
            assert!(preserve(&mut device, &candidate(), &mut s).is_err());
            assert_eq!(s.count, 0);
        }
        for fault in 0..5 {
            let mut device = observed();
            match fault {
                0 => device.second_eeprom_mismatch = true,
                1 => device.second_config_mismatch = true,
                2 => device.second_rom = Some(stock()),
                3 => device.info[11] ^= 1,
                _ => device.eeprom[0x40] = 0x100,
            }
            let mut s = job::State::new();
            assert!(preserve(&mut device, &candidate(), &mut s).is_err());
            assert_eq!(s.count, 0);
        }
        let (result, s) = run(&mut observed(), &candidate());
        assert!(result.is_err());
        assert_eq!(s.count, 0);
    }

    #[test]
    fn preserve_does_not_mask_a_change_back_to_ff_on_any_pass() {
        let target = candidate();
        let programmed = 3 + 2 * target.iter().filter(|&&v| v != 0).count();
        for (pass, pulses) in [(1, 0), (2, 0), (3, 1), (4, programmed)] {
            let mut device = observed();
            device.changed_pass = pass;
            let mut s = job::State::new();
            assert!(preserve(&mut device, &target, &mut s).is_err());
            assert_eq!(s.count, pulses);
            assert_ne!(s.step, 5);
        }
    }

    fn stock() -> [u16; 2048] { image::stock().unwrap() }
    fn known_prior() -> [u16; 2048] {
        let raw = include_bytes!("synthetic-prior.bin");
        assert_eq!(protocol::sha256(raw), protocol::KNOWN_PRIOR_HASH);
        image::selected(raw, &protocol::KNOWN_PRIOR_HASH, &stock()).unwrap()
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
        assert_eq!(job::classify(&prior, &stock(), &target, &[]), 4);
        assert_eq!(job::classify(&prior, &stock(), &target, &[&prior_hash]), 5);
        assert_eq!(job::run(&mut d, &stock(), &target, &image::hash(&target), Some(&prior_hash), &mut [0; 2048], &mut s), Ok(()));
        assert_eq!(s.count, 1 + 2 * target.iter().filter(|&&v| v != 0).count() + 2);
        assert_eq!(d.rom, target);
        assert_eq!(d.cfg, protocol::RECEIVER_CONFIG);
        assert_eq!(d.info, protocol::INFO_ROW);
        let stock = stock();
        assert_eq!(image::selected(image::STOCK, &protocol::ROM_HASH, &stock), Ok(stock));
        assert_eq!(job::classify(&stock, &stock, &stock, &[]), 2);
        let mut s = job::State::new(); s.rom_valid = true;
        let mut d = Mock::new(prior);
        assert_eq!(job::run(&mut d, &stock, &stock, &protocol::ROM_HASH, Some(&prior_hash), &mut [0; 2048], &mut s), Ok(()));
        assert_eq!(d.rom, stock);
        assert_eq!(s.count, 1 + 2 * stock.iter().filter(|&&v| v != 0).count() + 2);
        prior[0x64e] ^= 1;
        assert_eq!(job::classify(&prior, &stock, &target, &[&prior_hash]), 4);
    }
    #[test] fn two_trusted_prior_hashes_cannot_change_between_preflight_reads() {
        let mut first = candidate(); let first_hash = image::hash(&first);
        let second = known_prior();
        assert_eq!(job::classify(&first, &stock(), &stock(), &[&first_hash]), 5);
        assert_eq!(job::classify(&second, &stock(), &stock(), &[&first_hash]), 5);
        let mut d = Mock::new(first); d.second_rom = Some(second);
        let mut s = job::State::new(); s.rom_valid = true;
        assert!(job::run(&mut d, &stock(), &stock(), &protocol::ROM_HASH, Some(&first_hash), &mut [0; 2048], &mut s).is_err());
        assert_eq!(s.count, 0);
    }
    #[test] fn exact_current_rom_is_default_trusted_for_next_and_stock() {
        let prior = known_prior();
        assert_eq!(job::classify(&prior, &stock(), &stock(), &[]), 5);
        let mut next = candidate();
        let mut s = job::State::new(); s.rom_valid = true;
        let mut d = Mock::new(prior);
        assert_eq!(job::run(&mut d, &stock(), &next, &image::hash(&next), None, &mut [0; 2048], &mut s), Ok(()));
        assert_eq!(s.count, 1 + 2 * next.iter().filter(|&&v| v != 0).count() + 2);
        let mut s = job::State::new(); s.rom_valid = true;
        let mut d = Mock::new(prior);
        let stock = stock();
        assert_eq!(job::run(&mut d, &stock, &stock, &protocol::ROM_HASH, None, &mut [0; 2048], &mut s), Ok(()));
        assert_eq!(s.count, 3 + 2 * stock.iter().filter(|&&w| w != 0).count());
        next[0x64e] ^= 1;
        assert_eq!(job::classify(&next, &stock, &stock, &[]), 4);
    }
    #[test]
    #[ignore = "requires SELECTED_SOURCE, SELECTED_SHA, CURRENT_A and CURRENT_B"]
    fn pinned_preserve_round_trip() {
        let target = selected(Path::new(&env::var("SELECTED_SOURCE").unwrap()), &env::var("SELECTED_SHA").unwrap());
        let a = std::fs::read(env::var("CURRENT_A").unwrap()).unwrap();
        let b = std::fs::read(env::var("CURRENT_B").unwrap()).unwrap();
        assert!(a == b && a.len() == 128);
        let installed = match (env::var("CURRENT_ROM"), env::var("SELECTED_FROM_SHA")) {
            (Ok(path), Ok(pin)) => {
                assert_eq!(pin.len(), 64);
                selected(Path::new(&path), &pin)
            }
            (Err(env::VarError::NotPresent), Err(env::VarError::NotPresent)) => known_prior(),
            _ => panic!("provide CURRENT_ROM and SELECTED_FROM_SHA together"),
        };
        let mut device = Mock::new(installed);
        device.eeprom = core::array::from_fn(|i| u16::from(a[i]));
        let before = device;
        let mut state = job::State::new();
        state.rom_valid = true;
        let pin = image::hash(&installed);
        if pin != protocol::KNOWN_PRIOR_HASH {
            let mut unpinned = before;
            let mut denied = job::State::new();
            assert!(preserve(&mut unpinned, &target, &mut denied).is_err());
            assert_eq!(denied.count, 0);
        }
        let plan = upload::Plan { mode: operations::Mode::Preserve, target: image::hash(&target), prior: pin };
        job::uploaded(&mut device, plan, &target, &mut [0; 2048], &mut state).unwrap();
        assert_eq!(device.rom, target);
        assert!(device.eeprom == before.eeprom);
        assert_eq!(state.count, 3 + 2 * target.iter().filter(|&&w| w != 0).count());
        assert_eq!(device.eeprom_reads, 4);
        let raw_hash = protocol::sha256_128(&device.eeprom.map(|v| v as u8));
        for pass in [0x10, 0x11, 0x30, 0x60] {
            for (i, part) in raw_hash.chunks_exact(4).enumerate() {
                let index = 0x800 + pass * 0x10 + i as u16;
                let row = state.diagnostics.items[..state.diagnostics.len].iter()
                    .find(|e| e.kind == job::HASH && e.phase == index).unwrap();
                assert_eq!(row.words[0].to_be_bytes(), part[..2]);
                assert_eq!(row.words[1].to_be_bytes(), part[2..]);
            }
        }
        let mut state = job::State::new();
        assert!(job::rollback(&mut device, &image::hash(&target), None, &mut [0; 2048], &mut state, job::EepromPolicy::Strict).is_err());
        assert_eq!(state.count, 0);
        let mut state = job::State::new();
        let rollback = upload::Plan { mode: operations::Mode::StockPreserve, target: protocol::ROM_HASH, prior: plan.target };
        job::uploaded(&mut device, rollback, &stock(), &mut [0; 2048], &mut state).unwrap();
        assert_eq!(device.rom, stock());
        assert!(device.eeprom == before.eeprom);
        assert_eq!(device.cfg, before.cfg);
        assert_eq!(device.info, before.info);
    }

    #[test]
    #[ignore = "requires SELECTED_SOURCE and SELECTED_SHA"]
    fn pinned_image_round_trip_without_from_hash() {
        let path = env::var("SELECTED_SOURCE").expect("SELECTED_SOURCE");
        let sha = env::var("SELECTED_SHA").expect("SELECTED_SHA");
        assert_eq!(sha.len(), 64);
        let target = selected(Path::new(&path), &sha);
        let mut device = Mock::new(known_prior());
        let before = device;
        run(&mut device, &target).0.unwrap();
        assert_eq!(device.rom, target);
        let mut state = job::State::new();
        job::rollback(&mut device, &image::hash(&target), None, &mut [0; 2048], &mut state, job::EepromPolicy::Strict).unwrap();
        assert_eq!(device.rom, stock());
        assert_eq!(state.count, 1 + 2 * stock().iter().filter(|&&v| v != 0).count() + 2);
        assert_eq!(device.cfg, before.cfg);
        assert_eq!(device.info, before.info);
        assert_eq!(device.eeprom, before.eeprom);
    }

    #[test]
    fn usb_job_requires_the_exact_pinned_prior_even_for_known_or_blank_devices() {
        let target = candidate();
        let mut plan = upload::Plan { mode: operations::Mode::W, target: image::hash(&target), prior: [0xab; 32] };
        for old in [stock(), known_prior(), [0;2048], target] {
            let mut device = Mock::new(old);
            let mut state = job::State::new();
            assert!(job::uploaded(&mut device, plan, &target, &mut [0;2048], &mut state).is_err());
            assert_eq!(state.count, 0);
            assert!(device.rom == old);
        }
        let mut absent = Mock::new([0x3fff; 2048]);
        plan.prior = image::hash(&absent.rom);
        let mut state = job::State::new();
        assert!(job::uploaded(&mut absent, plan, &target, &mut [0;2048], &mut state).is_err());
        assert_eq!(state.count, 0);
        plan.prior = protocol::ROM_HASH;
        let mut device = Mock::new(stock());
        let mut state = job::State::new();
        let mut corrupted = target;
        corrupted[2047] ^= 1;
        assert!(job::uploaded(&mut device, plan, &corrupted, &mut [0;2048], &mut state).is_err());
        assert_eq!((state.count, device.rom_reads), (0, 0));
        job::uploaded(&mut device, plan, &target, &mut [0;2048], &mut state).unwrap();
        assert!(device.rom == target);
    }

    #[test]
    fn rollback_trusts_the_embedded_target_without_an_extra_source_pin() {
        let installed = candidate();
        let pin = image::hash(&installed);
        let mut device = Mock::new(installed);
        let mut state = job::State::new();
        job::rollback(&mut device, &pin, None, &mut [0; 2048], &mut state, job::EepromPolicy::Strict).unwrap();
        assert_eq!(device.rom, stock());
        assert_eq!(state.count, 1 + 2 * stock().iter().filter(|&&v| v != 0).count() + 2);
        let mut wrong = installed;
        wrong[0x749] ^= 1;
        let mut device = Mock::new(wrong);
        let mut state = job::State::new();
        assert!(job::rollback(&mut device, &pin, None, &mut [0; 2048], &mut state, job::EepromPolicy::Strict).is_err());
        assert_eq!(state.count, 0);
        job::rollback(&mut device, &pin, Some(&image::hash(&wrong)), &mut [0; 2048], &mut job::State::new(), job::EepromPolicy::Strict).unwrap();
        assert_eq!(device.rom, stock());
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
    #[test]
    fn target_release_runs_on_success_and_stop() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RELEASES: AtomicUsize = AtomicUsize::new(0);
        fn dispatch(result: Result<(), &'static str>) -> Result<(), &'static str> {
            let _release = operations::ReleasePower(|| { RELEASES.fetch_add(1, Ordering::Relaxed); });
            result?;
            Ok(())
        }
        dispatch(Ok(())).unwrap();
        assert_eq!(RELEASES.load(Ordering::Relaxed), 1);
        assert!(dispatch(Err("STOP")).is_err());
        assert_eq!(RELEASES.load(Ordering::Relaxed), 2);
    }
    #[test]
    fn unified_decoder_dispatches_complete_commands_across_usb_packets() {
        use operations::{Decoder, Mode};
        let mut decoder = Decoder::new();
        for (line, mode) in [
            ("CONFIG-READ", Mode::C), ("ARM-CONFIG-WRITE", Mode::CWrite),
            ("ARM-CONFIG-ERASE", Mode::CErase), ("G", Mode::G), ("Q", Mode::Q),
            ("EEPROM-READ", Mode::E), ("X", Mode::Reset), ("S", Mode::Status),
        ] {
            for b in line.bytes() { assert!(decoder.feed(b).is_none()); }
            assert_eq!(operations::decode(decoder.feed(b'\r').unwrap().unwrap()).unwrap().mode, mode);
            assert!(decoder.feed(b'\n').is_none());
        }
        let word = b"ARM-ROM-WORD 07ff 3fff\n".iter().find_map(|&b| decoder.feed(b).map(|r| r.and_then(operations::decode))).unwrap().unwrap();
        assert_eq!((word.mode, word.address, word.word), (Mode::Word, 0x7ff, 0x3fff));
    }

    #[test]
    fn malformed_or_interrupted_frames_cannot_arm() {
        let mut decoder = operations::Decoder::new();
        for line in ["ARM-STOCK-ROLLBACK", "ARM-SELECTED-ROM", "ARM-SELECTED-ROM-PRESERVE-0040", "ARM-STOCK-ROLLBACK-PRESERVE-0040",
                     "junkARM-SELECTED-ROM", "ARM-SELECTED-ROM extra", "ARM-SELECTED-ROMX", "ARM-EEPROM-RESTORE-0040",
                     "ARM-CONFIG-WRITE ", "ARM-ROM-WORD 800 1", "ARM-ROM-WORD 0 4000",
                     "ARM-ROM-WORD 0 1 extra", "ARM-ROM-WORD 0"] {
            for b in line.bytes() { assert!(decoder.feed(b).is_none()); }
            assert!(decoder.feed(b'\n').unwrap().and_then(operations::decode).is_err());
        }
        for b in [b'!'; 193].into_iter().chain("ARM-SELECTED-ROM".bytes()) { assert!(decoder.feed(b).is_none()); }
        assert!(decoder.feed(b'\n').unwrap().is_err());
        for b in b"ARM-SELECTED-" { assert!(decoder.feed(*b).is_none()); }
        decoder.reset();
        for b in b"ROM" { assert!(decoder.feed(*b).is_none()); }
        assert!(decoder.feed(b'\n').unwrap().and_then(operations::decode).is_err());
    }
}
