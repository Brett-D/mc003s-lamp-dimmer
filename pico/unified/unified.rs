use super::{delay_us, discharge, image, job, operations, output_setup, power_mv, power_off, power_on, protocol, read_id, reset_address, sequence, target_powered, Out, Target};
use usb_device::prelude::*;
use usbd_serial::SerialPort;
use operations::{Decoder, Mode};
use super::reader;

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

fn logged_phase<T>(reads: &mut ReadLog, index: usize, flash: bool, rails: &mut [u16; 12], f: impl FnOnce() -> Result<T, &'static str>) -> Result<T, &'static str> {
    let phase_index = reads.count;
    let result = reads.read(flash, f);
    if let Some(p) = reads.phases.get(phase_index) { rails[index*3..index*3+3].copy_from_slice(&p.rail); }
    result
}

impl reader::ProbePins for Target {
    #[inline(always)] fn sample_pads(&mut self) -> u16 { ((super::get(super::SIO + 4) >> super::D) & 7) as u16 }
}
#[derive(Default)]
struct ReadPort { probe: Option<reader::KeyProbe> }
impl reader::Port for ReadPort {
    #[inline(always)] fn mv(&mut self) -> u16 { power_mv() }
    #[inline(always)] fn hold_low(&mut self) { output_setup(); delay_us(3); }
    #[inline(always)] fn pins(&mut self) -> u16 { reader::ProbePins::sample_pads(&mut Target) }
    #[inline(always)] fn raise(&mut self, rise: &mut u16) -> bool { power_on(&mut 0, rise) }
    #[inline(always)] fn micros(&mut self) -> u32 { super::get(0x4005400c) }
    #[inline(always)] fn enter(&mut self, flash: bool) -> reader::Result<()> {
        if !flash { super::enter_eeprom(); }
        else if let Some(probe) = &mut self.probe { output_setup(); probe.keys(&mut Target)?; reset_address(); }
        else { super::enter(); }
        Ok(())
    }
    fn discharge(&mut self) -> Option<(u16, u16)> { discharge() }
    fn quiet(&mut self) { super::quiet(); }
}

struct ReadLog { phases: [reader::Phase; 21], count: usize, port: ReadPort }
impl ReadLog {
    fn read<T>(&mut self, flash: bool, f: impl FnOnce() -> reader::Result<T>) -> reader::Result<T> {
        let phase = self.phases.get_mut(self.count).ok_or("STOP - too many reader phases")?;
        self.count += 1; phase.read(&mut self.port, flash, f)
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
    if !protocol::BASELINE_EXTERNAL { return Err("STOP - external BACKUP_DIR is required for target writes"); }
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
    if matches!(mode, Mode::Word | Mode::EErase | Mode::EWrite | Mode::CErase | Mode::RErase | Mode::IWrite | Mode::CWrite)
        && !protocol::BASELINE_EXTERNAL {
        return Err("STOP - external BACKUP_DIR is required for target writes");
    }
    match mode {
        Mode::A => { phase(true, || { sequence::rom_setup(&mut Target, address); let value = sequence::Pins::read_word(&mut Target); if target_powered() { state.diagnostics.add(job::ROM, address, &[value, 0]); Ok(()) } else { Err("STOP - address read rail lost") } })?; }
        Mode::Addr => { phase(true, || { sequence::rom_setup(&mut Target, address); if target_powered() { Ok(()) } else { Err("STOP - address rail lost") } })?; }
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

fn reader_rom(out: &mut [u16; 2048]) -> Result<(), &'static str> {
    for i in 0..2048 {
        if i % 8 == 0 && !target_powered() { return Err("STOP - ROM rail lost"); }
        let address = 2047 - i;
        super::rom_setup(address as u16);
        out[address] = super::word();
    }
    if !target_powered() { return Err("STOP - ROM rail lost"); }
    reader::check_rom(out)
}

fn identify(id: &mut u16) -> Result<(), &'static str> {
    *id = read_id();
    reader::check_id(*id)?;
    if target_powered() { Ok(()) } else { Err("STOP - ID rail lost") }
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

fn ready(out: &mut Out) {
    let prefix = b"READY - selected ROM writer SHA256 ";
    out.data[..prefix.len()].copy_from_slice(prefix);
    let mut n = prefix.len();
    for b in protocol::SELECTED_HASH {
        out.data[n] = b"0123456789abcdef"[usize::from(b >> 4)];
        out.data[n + 1] = b"0123456789abcdef"[usize::from(b & 15)];
        n += 2;
    }
    let suffix = b" UNIFIED v1.0.5; FW ";
    out.data[n..n + suffix.len()].copy_from_slice(suffix);
    n += suffix.len();
    for b in protocol::FIRMWARE_HASH {
        out.data[n] = b"0123456789abcdef"[usize::from(b >> 4)];
        out.data[n + 1] = b"0123456789abcdef"[usize::from(b & 15)];
        n += 2;
    }
    let suffix = b"; S Q G I C L E R X\r\n";
    out.data[n..n + suffix.len()].copy_from_slice(suffix);
    n += suffix.len();
    out.len = n;
    out.pos = 0;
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
    let mut selected = [0; 2048];
    let mut scratch = [0; 2048];
    let mut rom_data = [0; 2048];
    let mut cfg_raw = [0; 8];
    let mut cfg_trim = [0; 8];
    let mut info_data = [0; 16];
    let mut eeprom_data = [0; 128];
    let mut valid = [0; 4];
    let mut backup = false;
    let mut rails = [0; 12];
    let mut rail_idx = 0usize;
    let mut reads = ReadLog { phases: [reader::Phase::EMPTY; 21], count: 0, port: ReadPort::default() };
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
            if busy { busy = false; mode = Mode::Idle; out.len = 0; }
        } else {
            let mut req = [0; 8];
            if let Ok(n) = serial.read(&mut req) {
                for &b in &req[..n] {
                    let Some(frame) = parser.feed(b) else { continue };
                    if busy { continue; }
                    let cmd = match frame { Ok(cmd) => cmd, Err(msg) => { if mode == Mode::Idle { out.error(msg); } break; } };
                    if cmd.mode == Mode::Reset {
                        reset(); mode = Mode::Idle; stage = 0; idx = 0; diag = 0; out.text(b"RESET - ready; no automatic retry\r\n"); break;
                    }
                    if mode != Mode::Idle { continue; }
                    if cmd.mode == Mode::Status {
                        let mv = power_mv(); out.words(b"RAIL MV ", None, &[mv, u16::from(protocol::rail_on(mv)), 0]); break;
                    }
                    mode = cmd.mode; address = cmd.address; word = cmd.word; busy = true;
                    stage = 0; idx = 0; diag = 0; rail_idx = 0; rails = [0; 12]; read_error = None;
                    reads.count = 0; chip = 0xffff; valid = [0; 4];
                    reads.port.probe = if mode == Mode::I { Some(reader::KeyProbe::default()) } else { None };
                    if matches!(mode, Mode::W | Mode::Stock) { out.text(b"ARMED - flash writer typed command accepted\r\n"); }
                    break;
                }
            }
        }
        if mode == Mode::Idle && now.wrapping_sub(last) >= 200_000 && serial.dtr() && out.len == 0 { last = now; ready(&mut out); }
        if mode != Mode::Idle && busy && out.len == 0 {
            let _release = operations::ReleasePower(super::end_power);
            if mode == Mode::W || mode == Mode::Stock {
                writer = job::State::new();
                if mode == Mode::Stock {
                    write_error = super::flash::run_stock(&mut scratch, &mut writer).err();
                } else {
                    writer.rom_valid = super::flash::load_image(&mut selected);
                    write_error = super::flash::run(&mut selected, &mut scratch, &mut writer).err();
                }
            } else if matches!(mode, Mode::A | Mode::Addr | Mode::Word | Mode::EWrite | Mode::EErase | Mode::CErase | Mode::RErase | Mode::IWrite | Mode::CWrite) {
                writer = job::State::new();
                write_error = op(mode, address, word, &mut writer).err();
            } else {
                let result = (|| -> Result<(), &'static str> {
                    if mode == Mode::Q {
                        logged_phase(&mut reads, 0, true, &mut rails, || {
                            identify(&mut chip)?; reset_address(); cfg_raw = super::config();
                            if !target_powered() || !tolerant(&cfg_raw) { return Err("STOP - raw config or rail mismatch"); }
                            Ok(())
                        })?;
                        valid[0] = u16::from(chip == 0x3f1a);
                    }
                    if mode == Mode::I {
                        logged_phase(&mut reads, 0, true, &mut rails, || identify(&mut chip))?;
                        valid[0] = u16::from(chip == 0x3f1a);
                    }
                    if mode == Mode::Q || mode == Mode::C {
                        if mode == Mode::C {
                            logged_phase(&mut reads, 0, true, &mut rails, || { cfg_raw = super::config(); if target_powered() { Ok(()) } else { Err("STOP - config rail lost") } })?;
                        }
                        logged_phase(&mut reads, 1, true, &mut rails, || {
                            reset_address(); super::load_trim(); sequence::Pins::set_address(&mut Target, 0);
                            cfg_trim = super::config();
                            if target_powered() { Ok(()) } else { Err("STOP - trim config rail lost") }
                        })?;
                        valid[1] = u16::from(tolerant(&cfg_raw) && tolerant(&cfg_trim));
                    }
                    if matches!(mode, Mode::A | Mode::Addr) {
                        logged_phase(&mut reads, 0, true, &mut rails, || { identify(&mut chip)?; reset_address(); super::rom_setup(address); if mode == Mode::A { word = super::word(); } if target_powered() { Ok(()) } else { Err("STOP - address read rail lost") } })?;
                    }
                    if mode == Mode::Q || mode == Mode::L {
                        info_data = logged_phase(&mut reads, if mode == Mode::Q { 2 } else { 0 }, true, &mut rails, info)?;
                        valid[2] = u16::from(info_data == protocol::INFO_ROW);
                    }
                    if mode == Mode::Q || mode == Mode::E {
                        eeprom_data = logged_phase(&mut reads, if mode == Mode::Q { 3 } else { 0 }, false, &mut rails, eeprom)?;
                        if mode == Mode::Q {
                            valid[3] = u16::from(eeprom_data.iter().all(|&v| v <= 0xff));
                            backup = eeprom_data.iter().zip(protocol::EEPROM_SOURCE).all(|(&v,b)| v == u16::from(b));
                        } else {
                            valid[3] = u16::from(eeprom_data.iter().zip(protocol::EEPROM_SOURCE).all(|(&v,b)| v == u16::from(b)));
                        }
                    }
                    if mode == Mode::G {
                        for _ in 0..20 {
                            let c = logged_phase(&mut reads, 0, true, &mut rails, || {
                                identify(&mut chip)?;
                                reset_address(); let c = cfg();
                                reset_address(); let mut row = [0; 16];
                                super::read_info(&mut row);
                                if !tolerant(&c) || row != protocol::INFO_ROW || !target_powered() { return Err("STOP - cycle ID/config/info mismatch"); }
                                Ok(c)
                            })?;
                            cfg_raw = c;
                            usb.poll(&mut [serial]);
                        }
                        logged_phase(&mut reads, 1, true, &mut rails, || reader_rom(&mut rom_data))?;
                    } else if mode == Mode::R { logged_phase(&mut reads, 0, true, &mut rails, || { identify(&mut chip)?; reset_address(); reader_rom(&mut rom_data) })?; }
                    Ok(())
                })();
                read_error = result.err();
            }
            busy = false; stage = 0; idx = 0; diag = 0;
        }
        if (mode == Mode::W || mode == Mode::Stock) && !busy && out.len == 0 {
            if stage == 0 { out.words(b"FLASH STEP ", None, &[writer.step as u16]); stage = 1; }
            else if stage == 1 && diag < writer.diagnostics.len { out.flash_event(&writer.diagnostics.items[diag]); diag += 1; }
            else if stage == 1 && idx < writer.count { out.words(b"PULSE ", Some(idx), &[writer.pulses[idx*2], writer.pulses[idx*2+1]]); idx += 1; }
            else if stage == 1 { if let Some(msg) = write_error { out.error(msg); } else { out.text(b"DONE - selected ROM verified; config/info/EEPROM unchanged\r\n"); } stage = 2; mode = Mode::Idle; }
        } else if matches!(mode, Mode::Word | Mode::EWrite | Mode::EErase | Mode::CErase | Mode::RErase | Mode::IWrite | Mode::CWrite) && !busy && out.len == 0 {
            if stage == 0 && diag < writer.diagnostics.len { out.flash_event(&writer.diagnostics.items[diag]); diag += 1; }
            else if stage == 0 && idx < writer.count { out.words(b"PULSE ", Some(idx), &[writer.pulses[idx*2], writer.pulses[idx*2+1]]); idx += 1; }
            else if stage == 0 { if let Some(msg) = write_error { out.error(msg); } else if mode == Mode::Addr { out.words(b"ADDR ", None, &[address]); } else { out.text(b"DONE - explicit operation complete\r\n"); } stage = 1; }
            else { if mode == Mode::Addr { out.text(b"DONE - address selected\r\n"); } mode = Mode::Idle; }
        } else if mode != Mode::Idle && !busy && out.len == 0 {
            if mode == Mode::Q && rail_idx < 4 {
                let i = rail_idx * 3;
                out.words(b"Q RAIL ", Some(rail_idx), &rails[i..i+3]);
                rail_idx += 1;
                continue;
            }
            if mode != Mode::Q && rail_idx < match mode { Mode::C | Mode::G => 2, Mode::I | Mode::L | Mode::E | Mode::R | Mode::A | Mode::Addr => 1, _ => 0 } {
                let i = rail_idx * 3;
                out.words(b"READ RAIL ", Some(rail_idx), &rails[i..i+3]);
                rail_idx += 1;
                continue;
            }
            let entry_base = match mode { Mode::Q => 4, Mode::C | Mode::G => 2, Mode::I | Mode::L | Mode::E | Mode::R | Mode::A | Mode::Addr => 1, _ => 0 };
            if rail_idx >= entry_base && rail_idx - entry_base < reads.count {
                let index = rail_idx - entry_base;
                out.words(b"READ ENTRY ", Some(index), &reads.phases[index].entry);
                rail_idx += 1; continue;
            }
            if let Some(probe) = reads.port.probe.take() {
                out.words(b"READ KEY ", None, &[probe.samples, probe.expected, probe.actual, probe.expected ^ probe.actual]);
                continue;
            }
            if rail_idx < 100 && reads.count > 0 && rail_idx >= match mode { Mode::Q => 4, Mode::C | Mode::G => 2, Mode::I | Mode::L | Mode::E | Mode::R | Mode::A | Mode::Addr => 1, _ => 0 } {
                let base = match mode { Mode::Q => 4, Mode::C | Mode::G => 2, Mode::I | Mode::L | Mode::E | Mode::R | Mode::A | Mode::Addr => 1, _ => 0 };
                let index = rail_idx - base;
                if index < reads.count { out.words(b"READ ENTRY ", Some(index), &reads.phases[index].entry); rail_idx += 1; continue; }
            }
            if chip != 0xffff && rail_idx == match mode { Mode::Q => 4 + reads.count, Mode::C | Mode::G => 2 + reads.count, Mode::I | Mode::L | Mode::E | Mode::R | Mode::A | Mode::Addr => 1 + reads.count, _ => usize::MAX } {
                out.words(b"READ ID ", None, &[chip]); rail_idx += 1; continue;
            }
            if rail_idx == match mode { Mode::Q => 5 + reads.count, Mode::C | Mode::G => 3 + reads.count, Mode::I | Mode::L | Mode::E | Mode::R | Mode::A | Mode::Addr => 2 + reads.count, _ => usize::MAX } {
                if let Some(msg) = read_error { out.error(msg); mode = Mode::Idle; rail_idx += 1; continue; }
            }
            if mode == Mode::A && stage == 0 { out.words(b"ADDR WORD ", Some(address as usize), &[word]); stage = 1; continue; }
            if mode == Mode::Addr && stage == 0 { out.words(b"ADDR ", None, &[address]); stage = 1; continue; }
            if !report(&mut out, mode, &cfg_raw, &cfg_trim, &info_data, &eeprom_data, chip, &valid, backup, &rom_data, &mut stage, &mut idx) {
                let text: &[u8] = match mode { Mode::Q => b"DONE - quick read-only checks; Q may be repeated\r\n", Mode::G => b"DONE - full ROM 2048 words\r\n", Mode::R => b"DONE - ROM 2048 words\r\n", _ => b"DONE - read-only\r\n" };
                out.text(text); mode = Mode::Idle;
            }
        }
        let tx_now = super::get(0x4005400c);
        if out.len > 0 && serial.dtr() && tx_now.wrapping_sub(last_tx) >= 1000 {
            let end = (out.pos + 60).min(out.len);
            if let Ok(n) = serial.write(&out.data[out.pos..end]) { last_tx = tx_now; out.pos += n; if out.pos == out.len { out.len = 0; out.pos = 0; } }
        }
    }
}
