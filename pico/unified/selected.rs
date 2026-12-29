use super::{discharge, output_setup, power_off, power_on, protocol, pulse_voltage, read_id, reset_address, sequence, Target};
use crate::{image, job};
pub use job::{State, Event, RAIL, ID, CFG, INFO, EEPROM, ROM, DIFF, DISCHARGE, HASH, CHECK};

const SELECTED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/selected-image.bin"));

pub fn load_image(out: &mut [u16; 2048]) -> bool {
    let stock = match image::stock() { Ok(v) => v, Err(_) => return false };
    let selected = match image::selected(SELECTED, &protocol::SELECTED_HASH, &stock) { Ok(v) => v, Err(_) => return false };
    *out = selected;
    true
}

struct Real;

fn enter_flash() {
    output_setup();
    sequence::enter_flash(&mut Target);
}

fn session<T>(phase: u16, s: &mut State, flash: bool, f: impl FnOnce(&mut State) -> Result<T, &'static str>) -> Result<T, &'static str> {
    let before = super::power_mv();
    if before == u16::MAX || before >= 100 {
        s.diagnostics.add(RAIL, phase, &[before, 0, 0]);
        power_off();
        return Err("STOP - rail not discharged before operation");
    }
    let ok = power_on(&mut 0, &mut 0);
    let after = super::power_mv();
    s.diagnostics.add(RAIL, phase, &[before, after, u16::from(ok)]);
    if !ok { power_off(); return Err("STOP - target rail failed"); }
    if flash { enter_flash(); } else { output_setup(); sequence::enter_eeprom(&mut Target); }
    let result = f(s);
    if result.is_err() {
        power_off();
        return result;
    }
    if let Some((elapsed, mv)) = discharge() {
        s.diagnostics.add(DISCHARGE, phase, &[elapsed, mv]);
    } else {
        s.diagnostics.add(DISCHARGE, phase, &[0xffff, super::power_mv()]);
        power_off();
        return Err("STOP - target discharge failed");
    }
    result
}

fn powered() -> bool { super::target_powered() }

fn trim_address() {
    sequence::load_trim(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG));
    sequence::Pins::set_address(&mut Target, 0);
}

fn pulse(s: &mut State, wait: u32) -> bool {
    let before = match pulse_voltage() { Some(v) => v, None => return false };
    sequence::program_pulse_wait(&mut Target, wait);
    let after = pulse_voltage().unwrap_or(u16::MAX);
    if !s.pulse(before, after) { return false; }
    super::delay_us(2);
    true
}

impl job::Device for Real {
    fn id(&mut self, phase: u16, s: &mut State) -> Result<u16, &'static str> {
        session(phase, s, true, |_| { let v = read_id(); if powered() { Ok(v) } else { Err("STOP - ID rail lost") } })
    }
    fn config(&mut self, phase: u16, s: &mut State) -> Result<[u16; 8], &'static str> {
        session(phase, s, true, |_| {
            reset_address();
            trim_address();
            let v = sequence::read_config(&mut Target);
            if powered() { Ok(v) } else { Err("STOP - config rail lost") }
        })
    }
    fn info(&mut self, phase: u16, s: &mut State) -> Result<[u16; 16], &'static str> {
        session(phase, s, true, |_| {
            let mut v = [0; 16];
            sequence::read_info(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG), &mut v);
            if powered() { Ok(v) } else { Err("STOP - info rail lost") }
        })
    }
    fn eeprom(&mut self, phase: u16, s: &mut State) -> Result<[u16; 128], &'static str> {
        session(phase, s, false, |_| {
            sequence::eeprom_setup(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG));
            let mut v = [0; 128];
            if sequence::read_words_checked(&mut Target, &mut v, |_| powered()) && powered() { Ok(v) } else { Err("STOP - EEPROM rail lost") }
        })
    }
    fn rom(&mut self, phase: u16, s: &mut State, out: &mut [u16; 2048]) -> Result<(), &'static str> {
        session(phase, s, true, |_| {
            trim_address();
            if sequence::read_rom(&mut Target, out, |_| powered()) && powered() { Ok(()) } else { Err("STOP - ROM rail lost") }
        })
    }
    fn erase(&mut self, phase: u16, s: &mut State) -> Result<(), &'static str> {
        session(phase, s, true, |s| {
            trim_address();
            sequence::rom_erase_prepare(&mut Target);
            let before = pulse_voltage().ok_or("STOP - erase voltage invalid before pulse")?;
            sequence::erase_pulse(&mut Target);
            let after = pulse_voltage().unwrap_or(u16::MAX);
            sequence::erase_finish(&mut Target);
            if !s.pulse(before, after) { return Err("STOP - erase voltage invalid after pulse"); }
            Ok(())
        })
    }
    fn restore_info(&mut self, phase: u16, s: &mut State) -> Result<(), &'static str> {
        for i in 0..2 {
            session(phase + i, s, true, |s| {
                if sequence::write_info(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG), &protocol::INFO_ROW, |_| pulse(s, 25)) { Ok(()) } else { Err("STOP - info restoration pulse failed") }
            })?;
        }
        Ok(())
    }
    fn program(&mut self, phase: u16, s: &mut State, selected: &[u16; 2048], restore_config: bool) -> Result<(), &'static str> {
        session(phase, s, true, |s| {
            let ok = if restore_config {
                sequence::write_config_rom(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG), &protocol::RECEIVER_CONFIG, selected, |_| pulse(s, 25))
            } else {
                sequence::write_rom_only(&mut Target, protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG), selected, |_| pulse(s, 25))
            };
            if ok { Ok(()) } else { Err("STOP - selected ROM/config pulse failed") }
        })
    }
}

pub fn run(rom: &mut [u16; 2048], scratch: &mut [u16; 2048], s: &mut State) -> Result<(), &'static str> {
    let stock = image::stock()?;
    job::run(&mut Real, &stock, rom, &protocol::SELECTED_HASH, protocol::FROM_HASH.as_ref(), scratch, s)
}

pub fn run_stock(rom: &mut [u16; 2048], scratch: &mut [u16; 2048], s: &mut State) -> Result<(), &'static str> {
    let stock = image::stock()?;
    *rom = stock;
    job::run(&mut Real, &stock, rom, &protocol::ROM_HASH, Some(&protocol::SELECTED_HASH), scratch, s)
}
