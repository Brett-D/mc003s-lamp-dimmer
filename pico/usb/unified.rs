use super::{delay_us, discharge, image, job, operations, output_setup, power_mv, power_off, power_on, protocol, read_id, reset_address, sequence, target_powered, Out, Target};
use usb_device::prelude::*;
use usbd_serial::SerialPort;
use operations::{Decoder, Mode};
use super::reader;
use crate::upload::{Plan, Reply, Upload};


#[cfg(feature = "unified")]
#[link_section = ".boot2"]
#[used]
static BOOT2: [u8; 256] = rp2040_boot2::BOOT_LOADER_W25Q080;

fn reset() {
    super::quiet();
    super::end_power();
}

fn phase<T>(flash: bool, f: impl FnOnce() -> Result<T, &'static str>) -> Result<T, &'static str> {
    if power_mv() >= 100 { power_off(); return Err("STOP - rail not discharged before read"); }
    if !power_on(&mut 0, &mut 0) { power_off(); return Err("STOP - read rail failed"); }
    if flash { output_setup(); sequence::enter_flash(&mut Target); }
    else { output_setup(); sequence::enter_eeprom(&mut Target); }
    let result = f();
    if result.is_err() || discharge().is_none() {
        power_off();
        if result.is_err() { return result; }
        return Err("STOP - read discharge failed");
    }

    result
}

impl reader::ProbePins for Target {
    #[inline(always)]
    fn sample_pads(&mut self) -> u16 {
        ((super::get(super::SIO + 4) >> super::D) & 7) as u16
    }
}

#[derive(Default)]
struct ReadPort {
    probe: Option<reader::KeyProbe>,
}

impl reader::Port for ReadPort {
    #[inline(always)]
    fn mv(&mut self) -> u16 { power_mv() }
    #[inline(always)]
    fn hold_low(&mut self) {
        output_setup();
        delay_us(3);
    }
    #[inline(always)]
    fn pins(&mut self) -> u16 {
        reader::ProbePins::sample_pads(&mut Target)
    }
    #[inline(always)]
    fn raise(&mut self, rise_us: &mut u16) -> bool { power_on(&mut 0, rise_us) }
    #[inline(always)]
    fn micros(&mut self) -> u32 { super::get(0x4005400c) }
    #[inline(always)]
    fn enter(&mut self, flash: bool) -> reader::Result<()> {
        if !flash {
            super::enter_eeprom();
        } else if let Some(probe) = &mut self.probe {
            output_setup();
            probe.keys(&mut Target)?;
            reset_address();
        } else {
            super::enter();
        }
        Ok(())
    }
    fn discharge(&mut self) -> Option<(u16, u16)> { discharge() }
    fn quiet(&mut self) { super::quiet(); }
}

struct ReadLog {
    phases: [reader::Phase; 21],
    count: usize,
    port: ReadPort,
}

impl ReadLog {
    fn read<T>(&mut self, flash: bool, f: impl FnOnce() -> reader::Result<T>) -> reader::Result<T> {
        let phase = self.phases.get_mut(self.count).ok_or("STOP - too many reader phases")?;
        self.count += 1;
        phase.read(&mut self.port, flash, f)
    }
}

fn trim_address() {
    sequence::load_trim(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG));
    sequence::Pins::set_address(&mut Target, 0);
}

fn cfg() -> [u16; 8] { super::config() }

fn info() -> Result<[u16; 16], &'static str> {
    let mut value = [0; 16];
    if super::read_info(&mut value) && target_powered() { Ok(value) } else { Err("STOP - info rail lost") }
}

fn eeprom() -> Result<[u16; 128], &'static str> {
    let mut value = [0; 128];
    if super::read_eeprom(&mut value) && target_powered() { Ok(value) } else { Err("STOP - EEPROM rail lost") }
}

fn pulse(state: &mut job::State, wait: u32) -> bool {
    let before = match super::pulse_voltage() { Some(v) => v, None => return false };
    sequence::program_pulse_wait(&mut Target, wait);
    let after = super::pulse_voltage().unwrap_or(u16::MAX);
    if !state.pulse(before, after) { return false; }
    delay_us(2);
    true
}

fn preservation_mode(allow_blank_eeprom: bool) -> Result<(), &'static str> {
    for _ in 0..2 {
        phase(true, || { if read_id() == 0x3f1a && target_powered() { Ok(()) } else { Err("STOP - ID mismatch") } })?;
        let c = phase(true, || { reset_address(); trim_address(); Ok(cfg()) })?;
        if c != protocol::RECEIVER_CONFIG { return Err("STOP - exact config mismatch"); }
        if phase(true, info)? != protocol::INFO_ROW { return Err("STOP - exact info/trim mismatch"); }
        let e = phase(false, eeprom)?;
        if e.iter().zip(protocol::EEPROM_SOURCE).any(|(&a,b)| a != u16::from(b))
            && !(allow_blank_eeprom && e.iter().all(|&v| v == 0xff)) { return Err("STOP - raw EEPROM mismatch"); }
    }
    Ok(())
}

fn preservation() -> Result<(), &'static str> { preservation_mode(false) }

fn op(mode: Mode, address: u16, word: u16, state: &mut job::State) -> Result<(), &'static str> {
    match mode {
        Mode::Word => {
            if address > 0x7ff || word > 0x3fff { return Err("STOP - invalid ROM address or 14-bit word"); }
            preservation()?;
            phase(true, || {
                sequence::rom_program_entry(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG));
                sequence::Pins::set_address(&mut Target, address);
                let current = { sequence::rom_setup(&mut Target, address); sequence::Pins::read_word(&mut Target) };
                if current & word != current { return Err("STOP - ROM word is not subset writable"); }
                sequence::rom_program_entry(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG));
                sequence::Pins::set_address(&mut Target, address);
                for _ in 0..2 { sequence::program_word(&mut Target, word); if !pulse(state, 25) { return Err("STOP - ROM word pulse failed"); } }
                Ok(())
            })?;
            let actual = phase(true, || { sequence::rom_setup(&mut Target, address); let v = sequence::Pins::read_word(&mut Target); if target_powered() { Ok(v) } else { Err("STOP - ROM word verify rail lost") } })?;
            if actual != word { return Err("STOP - ROM word verification mismatch"); }
        }
        Mode::EErase | Mode::EWrite => {
            preservation_mode(mode == Mode::EWrite)?;
            phase(false, || {
                sequence::eeprom_setup(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG));
                if mode == Mode::EErase {
                    sequence::erase_prepare(&mut Target);
                    let before = super::pulse_voltage().ok_or("STOP - EEPROM erase voltage invalid")?;
                    sequence::erase_pulse(&mut Target);
                    let after = super::pulse_voltage().unwrap_or(u16::MAX);
                    sequence::erase_finish(&mut Target);
                    if !state.pulse(before, after) { return Err("STOP - EEPROM erase pulse failed"); }
                } else if !sequence::write_all(&mut Target, &protocol::EEPROM_SOURCE, |_| pulse(state, 15)) {
                    return Err("STOP - EEPROM write pulse failed");
                }
                Ok(())
            })?;
            let value = phase(false, eeprom)?;
            if mode == Mode::EErase {
                if value.iter().any(|&v| v != 0xff) { return Err("STOP - EEPROM erase verification failed"); }
            } else if value.iter().zip(protocol::EEPROM_SOURCE).any(|(&a,b)| a != u16::from(b)) { return Err("STOP - EEPROM verification mismatch"); }
        }
        Mode::CErase | Mode::RErase => {
            preservation()?;
            phase(true, || {
                trim_address();
                if mode == Mode::CErase { sequence::Pins::command(&mut Target, 0x0e); sequence::Pins::delay(&mut Target, 10); }
                else { sequence::rom_erase_prepare(&mut Target); }
                let before = super::pulse_voltage().ok_or("STOP - erase voltage invalid")?;
                sequence::erase_pulse(&mut Target);
                let after = super::pulse_voltage().unwrap_or(u16::MAX);
                sequence::erase_finish(&mut Target);
                if !state.pulse(before, after) { return Err("STOP - erase pulse failed"); }
                Ok(())
            })?;
            if mode == Mode::RErase {
                let mut data = [0; 2048]; phase(true, || rom(&mut data))?;
                if data.iter().any(|&v| v != 0) { return Err("STOP - ROM erase verification failed"); }
                if phase(true, info)? != protocol::INFO_ROW { return Err("STOP - info changed during ROM erase"); }
            } else if phase(true, || { reset_address(); trim_address(); Ok(cfg()) })?.iter().any(|&v| v != 0) { return Err("STOP - config erase verification failed"); }
        }
        Mode::IWrite | Mode::CWrite => {
            phase(true, || { if read_id() == 0x3f1a && target_powered() { Ok(()) } else { Err("STOP - ID mismatch") } })?;
            let e = phase(false, eeprom)?;
            if e.iter().zip(protocol::EEPROM_SOURCE).any(|(&a,b)| a != u16::from(b)) { return Err("STOP - raw EEPROM mismatch"); }
            let current = phase(true, || { reset_address(); trim_address(); Ok(cfg()) })?;
            if current != protocol::RECEIVER_CONFIG && current != [0; 8] { return Err("STOP - config incompatible with explicit restore"); }
            if mode == Mode::IWrite {
                for _ in 0..2 {
                    phase(true, || { if sequence::write_info(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG), &protocol::INFO_ROW, |_| pulse(state, 25)) { Ok(()) } else { Err("STOP - info pulse failed") } })?;
                }
                if phase(true, info)? != protocol::INFO_ROW { return Err("STOP - info verification mismatch"); }
            } else {
                phase(true, || {
                    sequence::load_trim(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG));
                    if sequence::write_config(&mut Target, &protocol::RECEIVER_CONFIG, |_| pulse(state, 25)) { Ok(()) } else { Err("STOP - config pulse failed") }
                })?;
                if phase(true, || { reset_address(); trim_address(); Ok(cfg()) })? != protocol::RECEIVER_CONFIG { return Err("STOP - config verification mismatch"); }
            }
        }
        _ => {}
    }
    Ok(())
}

fn rom(out: &mut [u16; 2048]) -> Result<(), &'static str> {
    trim_address();
    if sequence::read_rom(&mut Target, out, |_| target_powered()) && target_powered() { Ok(()) } else { Err("STOP - ROM rail lost") }
}

fn identify(chip: &mut u16) -> reader::Result<()> {
    *chip = read_id();
    if !target_powered() { return Err("STOP - ID rail lost"); }
    reader::check_id(*chip)
}

fn reader_rom(chip: &mut u16, out: &mut [u16; 2048]) -> reader::Result<()> {
    identify(chip)?;
    reset_address();
    super::load_trim();
    super::set_address(0);
    if !tolerant(&cfg()) || !target_powered() { return Err("STOP - ROM entry config or rail mismatch"); }
    reset_address();
    for i in 0..2048 {
        if i % 8 == 0 && !target_powered() { return Err("STOP - ROM rail lost"); }
        let address = 2047 - i;
        super::rom_setup(address as u16);
        out[address] = super::word();
    }
    if !target_powered() { return Err("STOP - ROM rail lost"); }
    reader::check_rom(out)
}

fn tolerant(cfg: &[u16; 8]) -> bool {
    operations::receiver_config_for_read(cfg, &protocol::RECEIVER_CONFIG)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn reader_tolerance_only_word1_bit0() {
        let mut cfg = protocol::RECEIVER_CONFIG;
        assert!(tolerant(&cfg)); cfg[1] ^= 1; assert!(tolerant(&cfg)); cfg[1] ^= 3; assert!(!tolerant(&cfg));
    }
}

impl Out {
    fn append(&mut self, bytes: &[u8]) {
        self.data[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
    }

    fn hex_field(&mut self, bytes: &[u8]) {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        self.append(b" ");
        for &b in bytes {
            self.append(&[HEX[(b >> 4) as usize], HEX[(b & 15) as usize]]);
        }
    }

    fn ready(&mut self) {
        self.text(b"READY USBROM/2 v2.0.0 FW");
        self.hex_field(&protocol::FIRMWARE_HASH);
        self.append(b" STOCK");
        self.hex_field(&protocol::ROM_HASH);
        self.append(b"\r\n");
    }

    fn staged(&mut self, plan: Plan, tag: u32) {
        self.text(b"STAGED ");
        self.append(plan.name());
        self.hex_field(&plan.target);
        self.hex_field(&plan.prior);
        self.hex_field(&tag.to_be_bytes());
        self.append(b"\r\n");
    }
}

fn report(out: &mut Out, mode: Mode, cfg_raw: &[u16; 8], cfg_trim: &[u16; 8], info: &[u16; 16], eeprom: &[u16; 128], id: u16, valid: &[u16; 4], backup: bool, rom: &[u16; 2048], stage: &mut usize, idx: &mut usize) -> bool {
    if mode == Mode::Q || mode == Mode::I {
        if *stage == 0 { out.words(if mode == Mode::Q { b"Q ID " } else { b"ID " }, None, &[id, valid[0]]); *stage += 1; return true; }
    }
    if mode == Mode::Q || mode == Mode::C {
        if *stage == usize::from(mode == Mode::Q) {
            out.words(if mode == Mode::Q { b"Q CFG RAW " } else { b"CFG RAW " }, None, cfg_raw); *stage += 1; return true;
        }
        if *stage == 1 + usize::from(mode == Mode::Q) {
            out.words(if mode == Mode::Q { b"Q CFG TRIM " } else { b"CFG TRIM " }, None, cfg_trim); *stage += 1; return true;
        }
    }
    if mode == Mode::Q || mode == Mode::L {
        if *stage == 3 || (mode == Mode::L && *stage == 0) {
            out.words(if mode == Mode::Q { b"Q INFO " } else { b"INFO " }, Some(0x68), &info[..8]); *stage += 1; return true;
        }
        if *stage == 4 || (mode == Mode::L && *stage == 1) {
            out.words(if mode == Mode::Q { b"Q INFO " } else { b"INFO " }, Some(0x70), &info[8..]); *stage += 1; return true;
        }
    }
    if mode == Mode::Q && *stage == 5 { out.words(b"Q VALID ", None, valid); *stage += 1; return true; }
    if mode == Mode::Q && *stage == 6 { out.words(b"Q BACKUP ", None, &[u16::from(backup)]); *stage += 1; return true; }
    if mode == Mode::Q || mode == Mode::E {
        if *stage == 7 || mode == Mode::E {
            if *idx < 128 {
                out.words(if mode == Mode::Q { b"Q EEPROM " } else { b"EEPROM " }, Some(*idx), &eeprom[*idx..*idx + 16]); *idx += 16; return true;
            }
            *stage = 8;
        }
    }
    if mode == Mode::R || mode == Mode::G {
        if *idx < 2048 {
            let end = core::cmp::min(*idx + 32, 2048);
            out.words(b"ROM ", Some(*idx), &rom[*idx..end]); *idx = end; return true;
        }
        if *stage < 8 { let h = image::hash(rom); let i = *stage; let b = &h[i*4..i*4+4]; out.words(b"ROM HASH ", Some(i), &[u16::from_be_bytes([b[0], b[1]]), u16::from_be_bytes([b[2], b[3]])]); *stage += 1; return true; }
    }
    false
}

pub fn run<'a>(usb: &mut UsbDevice<'a, rp2040_hal::usb::UsbBus>, serial: &mut SerialPort<'a, rp2040_hal::usb::UsbBus>) -> ! {
    let mut out = Out::new();
    let mut writer = job::State::new();
    let mut mode = Mode::Idle;
    let mut parser = Decoder::new();
    let mut upload = Upload::new();
    let mut armed = None;
    let mut selected = [0; 2048];
    let mut scratch = [0; 2048];
    let mut rom_data = [0; 2048];
    let mut cfg_raw = [0; 8];
    let mut cfg_trim = [0; 8];
    let mut info_data = [0; 16];
    let mut eeprom_data = [0; 128];
    let mut valid = [0; 4];
    let mut backup = false;
    let mut reads = ReadLog { phases: [reader::Phase::EMPTY; 21], count: 0, port: ReadPort::default() };
    let mut rail_idx = 0usize;
    let mut read_error = None::<&'static str>;
    let mut chip = 0;
    let mut stage = 0usize;
    let mut idx = 0usize;
    let mut diag = 0usize;
    let mut busy = false;
    let mut write_error = None::<&'static str>;
    let mut last = super::get(0x4005400c);
    let mut last_tx = last;
    let mut address = 0u16;
    let mut word = 0u16;
    reset();
    loop {
        usb.poll(&mut [serial]);
        let now = super::get(0x4005400c);
        if !serial.dtr() {
            parser.reset();
            upload.clear();
            if armed.take().is_some() { selected.fill(0); }
            if busy {
                // A request queued behind the USB acknowledgement has not started yet.
                busy = false;
                mode = Mode::Idle;
                out.len = 0;
            }
            if mode == Mode::Idle { out.len = 0; out.pos = 0; }
        } else if upload.expired(now) && out.len == 0 {
            upload.clear();
            parser.reset();
            out.error("STOP - upload expired");
        } else if out.len == 0 && !busy {
            let mut req = [0; 64];
            if let Ok(n) = serial.read(&mut req) {
                for &b in &req[..n] {
                    let Some(frame) = parser.feed(b) else { continue };
                    if mode != Mode::Idle { continue; }
                    let cmd = match frame.and_then(|line| upload.handle(line, now, &mut selected)) {
                        Ok(Reply::Command(cmd)) => cmd,
                        Ok(Reply::Ack(next)) => {
                            out.words(b"ACK ", None, &[next]);
                            break;
                        }
                        Ok(Reply::Staged(plan, tag)) => {
                            out.staged(plan, tag);
                            break;
                        }
                        Ok(Reply::Armed(plan)) => {
                            armed = Some(plan);
                            operations::Command { mode: plan.mode, address: 0, word: 0 }
                        }
                        Err(msg) => {
                            upload.clear();
                            out.error(msg);
                            break;
                        }
                    };
                    if cmd.mode == Mode::Reset {
                        reset();
                        mode = Mode::Idle;
                        out.text(b"RESET - ready; no automatic retry\r\n");
                        break;
                    }
                    if cmd.mode == Mode::Status {
                        let mv = power_mv();
                        out.words(b"RAIL MV ", None, &[mv, u16::from(protocol::rail_on(mv)), 0]);
                        break;
                    }
                    mode = cmd.mode;
                    address = cmd.address;
                    word = cmd.word;
                    busy = true;
                    rail_idx = 0;
                    reads.count = 0;
                    reads.port.probe = (mode == Mode::I).then(reader::KeyProbe::default);
                    chip = 0xffff;
                    valid = [0; 4];
                    read_error = None;
                    if matches!(mode, Mode::Preserve | Mode::StockPreserve) {
                        out.text(b"ARMED - ROM only; preserve current EEPROM 0040\r\n");
                    } else if matches!(mode, Mode::W | Mode::Stock) {
                        out.text(b"ARMED - flash writer typed command accepted\r\n");
                    }
                    break;
                }
            }
        }
        if mode == Mode::Idle && !upload.active() && now.wrapping_sub(last) >= 200_000 && serial.dtr() && out.len == 0 { last = now; out.ready(); }
        if mode != Mode::Idle && busy && out.len == 0 {
            let _release = operations::ReleasePower(super::end_power);
            if matches!(mode, Mode::W | Mode::Stock | Mode::Preserve | Mode::StockPreserve) {
                writer = job::State::new();
                write_error = match armed.take() {
                    Some(plan) if plan.mode == mode => super::flash::run(plan, &selected, &mut scratch, &mut writer).err(),
                    _ => Some("STOP - no matching staged image"),
                };
                selected.fill(0);
            } else if matches!(mode, Mode::Word | Mode::EWrite | Mode::EErase | Mode::CErase | Mode::RErase | Mode::IWrite | Mode::CWrite) {
                writer = job::State::new();
                write_error = op(mode, address, word, &mut writer).err();
            } else {
                let result = (|| -> Result<(), &'static str> {
                    if matches!(mode, Mode::A | Mode::Addr) {
                        reads.read(true, || {
                            identify(&mut chip)?;
                            reset_address();
                            super::rom_setup(address);
                            if mode == Mode::A { word = super::word(); }
                            if target_powered() { Ok(()) } else { Err("STOP - address read rail lost") }
                        })?;
                    }
                    if matches!(mode, Mode::I | Mode::Q | Mode::C) {
                        reads.read(true, || {
                            identify(&mut chip)?;
                            if mode != Mode::I {
                                reset_address();
                                cfg_raw = cfg();
                                if !target_powered() || !tolerant(&cfg_raw) { return Err("STOP - raw config or rail mismatch"); }
                            }
                            Ok(())
                        })?;
                        valid[0] = 1;
                    }
                    if matches!(mode, Mode::Q | Mode::C) {
                        reads.read(true, || {
                            reset_address(); super::load_trim(); super::set_address(0);
                            cfg_trim = super::config();
                            if !target_powered() || !tolerant(&cfg_trim) { return Err("STOP - trim config or rail mismatch"); }
                            Ok(())
                        })?;
                        valid[1] = 1;
                    }
                    if matches!(mode, Mode::Q | Mode::L) {
                        info_data = reads.read(true, info)?;
                        if info_data != protocol::INFO_ROW { return Err("STOP - reader info/trim mismatch"); }
                        valid[2] = 1;
                    }
                    if matches!(mode, Mode::Q | Mode::E) {
                        eeprom_data = reads.read(false, eeprom)?;
                        if eeprom_data.iter().any(|&v| v > 0xff) { return Err("STOP - invalid EEPROM response"); }
                        valid[3] = 1;
                        backup = eeprom_data.iter().zip(protocol::EEPROM_SOURCE).all(|(&v,b)| v == u16::from(b));
                    }
                    if mode == Mode::G {
                        for _ in 0..20 {
                            let c = reads.read(true, || {
                                identify(&mut chip)?;
                                reset_address();
                                let c = cfg();
                                reset_address();
                                let row = info()?;
                                if !tolerant(&c) || row != protocol::INFO_ROW || !target_powered() { return Err("STOP - cycle config/info mismatch"); }
                                Ok(c)
                            })?;
                            cfg_raw = c;
                            usb.poll(&mut [serial]);
                        }
                    }
                    if matches!(mode, Mode::R | Mode::G) {
                        reads.read(true, || reader_rom(&mut chip, &mut rom_data))?;
                    }
                    Ok(())
                })();
                read_error = result.err();
            }
            busy = false;
            stage = 0;
            idx = 0;
            diag = 0;
        }
        if matches!(mode, Mode::W | Mode::Stock | Mode::Preserve | Mode::StockPreserve) && !busy && out.len == 0 {
            if stage == 0 { out.words(b"FLASH STEP ", None, &[writer.step as u16]); stage = 1; }
            else if stage == 1 && diag < writer.diagnostics.len { out.flash_event(&writer.diagnostics.items[diag]); diag += 1; }
            else if stage == 1 && idx < writer.count { out.words(b"PULSE ", Some(idx), &[writer.pulses[idx*2], writer.pulses[idx*2+1]]); idx += 1; }
            else if stage == 1 {
                if let Some(msg) = write_error { out.error(msg); }
                else if matches!(mode, Mode::Preserve | Mode::StockPreserve) { out.text(b"DONE - ROM verified; current EEPROM 0040 preserved\r\n"); }
                else { out.text(b"DONE - selected ROM verified; config/info/EEPROM unchanged\r\n"); }
                stage = 2;
                mode = Mode::Idle;
            }
        } else if matches!(mode, Mode::Word | Mode::EWrite | Mode::EErase | Mode::CErase | Mode::RErase | Mode::IWrite | Mode::CWrite) && !busy && out.len == 0 {
            if stage == 0 && diag < writer.diagnostics.len { out.flash_event(&writer.diagnostics.items[diag]); diag += 1; }
            else if stage == 0 && idx < writer.count { out.words(b"PULSE ", Some(idx), &[writer.pulses[idx*2], writer.pulses[idx*2+1]]); idx += 1; }
            else {
                if let Some(msg) = write_error { out.error(msg); } else { out.text(b"DONE - explicit operation complete\r\n"); }
                mode = Mode::Idle;
            }
        } else if mode != Mode::Idle && !busy && out.len == 0 {
            if rail_idx < reads.count * 2 {
                let i = rail_idx / 2;
                if rail_idx % 2 == 0 {
                    out.words(if mode == Mode::Q { b"Q RAIL " } else { b"READ RAIL " }, Some(i), &reads.phases[i].rail);
                } else {
                    out.words(b"READ ENTRY ", Some(i), &reads.phases[i].entry);
                }
                rail_idx += 1;
            } else if let Some(probe) = reads.port.probe.take() {
                out.words(b"READ KEY ", None, &[probe.samples, probe.expected, probe.actual, probe.expected ^ probe.actual]);
            } else if chip != 0xffff && stage == 0 && idx == 0 && rail_idx == reads.count * 2 {
                out.words(b"READ ID ", None, &[chip]);
                rail_idx += 1;
            } else if let Some(msg) = read_error {
                out.error(msg);
                mode = Mode::Idle;
            } else if mode == Mode::A && stage == 0 {
                out.words(b"ADDR WORD ", Some(address as usize), &[word]);
                stage = 1;
            } else if mode == Mode::Addr && stage == 0 {
                out.words(b"ADDR ", None, &[address]);
                stage = 1;
            } else if !report(&mut out, mode, &cfg_raw, &cfg_trim, &info_data, &eeprom_data, chip, &valid, backup, &rom_data, &mut stage, &mut idx) {
                let text: &[u8] = match mode { Mode::Q => b"DONE - quick read-only checks; Q may be repeated\r\n", Mode::G => b"DONE - full ROM 2048 words\r\n", Mode::R => b"DONE - ROM 2048 words\r\n", _ => b"DONE - read-only\r\n" };
                out.text(text); mode = Mode::Idle;
            }
        }
        // Drain buffered reports in short USB packets, never while generating target pulses.
        let tx_now = super::get(0x4005400c);
        if out.len > 0 && serial.dtr() && tx_now.wrapping_sub(last_tx) >= 1000 {
            let end = (out.pos + 60).min(out.len);
            if let Ok(n) = serial.write(&out.data[out.pos..end]) {
                last_tx = tx_now;
                out.pos += n;
                if out.pos == out.len { out.len = 0; out.pos = 0; }
            }
        }
    }
}
