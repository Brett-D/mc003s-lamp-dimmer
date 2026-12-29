#![no_std]
#![no_main]

#[cfg(any(not(feature = "unified"), feature = "eeprom-writer"))]
compile_error!("The USB programmer supports only the unified build");

mod upload;

use rp2040_hal as hal;
use usb_device::{class_prelude::UsbBusAllocator, prelude::*};
use usbd_serial::SerialPort;

#[cfg(feature = "flash-writer")]
#[cfg(not(feature = "selected-writer"))]
mod flash;
#[cfg(feature = "selected-writer")]
#[path = "selected.rs"]
mod flash;
#[cfg(feature = "selected-writer")]
mod image;
#[cfg(feature = "selected-writer")]
mod job;
#[cfg(feature = "unified")]
mod unified;
#[cfg(feature = "unified")]
mod operations;
#[cfg(feature = "unified")]
mod reader;
mod protocol;
#[cfg(any(feature = "eeprom-writer", feature = "flash-writer"))]
mod sequence;

const SIO: usize = 0xd0000000;
const PADS: usize = 0x4001c004;
const D: u32 = 2;
const C: u32 = 3;
const M: u32 = 4;
#[cfg(feature = "gpio-power")]
const POWER_MASK: u32 = (1 << 6) | (1 << 7) | (1 << 8) | (1 << 9);
#[cfg(feature = "gpio-power")]
const ADC: usize = 0x4004c000;

#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn get(addr: usize) -> u32 {
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn set(addr: usize, val: u32) {
    unsafe { core::ptr::write_volatile(addr as *mut u32, val) }
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn line(n: u32, high: bool) {
    set(SIO + if high { 0x14 } else { 0x18 }, 1 << n);
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn data_input() {
    set(SIO + 0x28, 1 << D);
    set(PADS + D as usize * 4, 0x42 | 0x08);
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn data_output() {
    set(PADS + D as usize * 4, 0x42);
    set(SIO + 0x24, 1 << D);
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn quiet() {
    line(D, false);
    line(C, false);
    line(M, false);
    set(SIO + 0x28, (1 << D) | (1 << C) | (1 << M));
    set(PADS + D as usize * 4, 0x42);
    set(PADS + C as usize * 4, 0x42);
    set(PADS + M as usize * 4, 0x42);
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn output_setup() {
    line(D, false);
    line(C, false);
    line(M, false);
    data_output();
    set(SIO + 0x24, (1 << C) | (1 << M));
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn delay_us(us: u32) {
    let start = get(0x4005400c);
    while get(0x4005400c).wrapping_sub(start) < us {
        core::hint::spin_loop();
    }
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn bits(value: u32, width: u8) {
    #[cfg(feature = "eeprom-writer")]
    {
        sequence::Pins::bits(&mut Target, value, width);
        return;
    }
    #[cfg(not(feature = "eeprom-writer"))]
    {
        for i in 0..width {
            line(D, protocol::bit(value, width, i));
            delay_us(3);
            line(C, true);
            delay_us(3);
            line(C, false);
            delay_us(3);
        }
    }
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn command(value: u32) {
    #[cfg(feature = "eeprom-writer")]
    {
        sequence::Pins::command(&mut Target, value);
        return;
    }
    #[cfg(not(feature = "eeprom-writer"))]
    {
        line(C, false);
        line(D, false);
        delay_us(3);
        line(M, true);
        bits(value, 8);
        line(M, false);
        delay_us(3);
    }
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn reset_address() {
    command(0x0f);
    set_address(0);
    delay_us(1000);
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn set_address(address: u16) {
    #[cfg(feature = "eeprom-writer")]
    {
        sequence::Pins::set_address(&mut Target, address);
        return;
    }
    #[cfg(not(feature = "eeprom-writer"))]
    {
        command(0x0b);
        bits(u32::from(address), 11);
        delay_us(3);
    }
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn enter() {
    output_setup();
    delay_us(125);
    for _ in 0..60 {
        line(D, false);
        line(C, false);
        delay_us(3);
        line(M, true);
        bits(protocol::KEY, 32);
        line(M, false);
        delay_us(10);
    }
    reset_address();
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn enter_eeprom() {
    #[cfg(feature = "eeprom-writer")]
    {
        output_setup();
        sequence::enter_eeprom(&mut Target);
        return;
    }
    #[cfg(not(feature = "eeprom-writer"))]
    {
        output_setup();
        delay_us(125);
        for _ in 0..20 {
            line(D, false);
            line(C, false);
            delay_us(3);
            line(M, true);
            bits(protocol::EEPROM_KEY, 32);
            bits(0, 4);
            line(M, false);
            delay_us(10);
        }
        set_address(0);
        command(0x0f);
    }
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn word() -> u16 {
    #[cfg(feature = "eeprom-writer")]
    {
        return sequence::Pins::read_word(&mut Target);
    }
    #[cfg(not(feature = "eeprom-writer"))]
    {
        command(0x09);
        data_input();
        delay_us(10);
        let mut value = 0;
        for _ in 0..14 {
            delay_us(3);
            line(C, true);
            delay_us(3);
            line(C, false);
            delay_us(4);
            value = protocol::collect(value, get(SIO + 4) & (1 << D) != 0);
        }
        data_output();
        value
    }
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn read_id() -> u16 {
    command(0x03);
    word()
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn config() -> [u16; 8] {
    config_variant(true, true, false)
}
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn config_variant(initial_zero: bool, following_zero: bool, extra_clock: bool) -> [u16; 8] {
    command(0x07);
    if initial_zero {
        command(0x00);
    }
    let mut cfg = [0; 8];
    for value in &mut cfg {
        *value = word();
        command(0x06);
        if extra_clock {
            line(C, true);
            delay_us(1);
            line(C, false);
        }
        if following_zero {
            command(0x00);
        }
    }
    cfg
}
fn target_powered() -> bool {
    sensed()
}
fn sensed() -> bool {
    #[cfg(feature = "gpio-power")]
    return protocol::rail_on(power_mv());
    #[cfg(not(feature = "gpio-power"))]
    return get(SIO + 4) & (1 << 5) != 0;
}
#[cfg(feature = "gpio-power")]
fn power_init() {
    for n in 6..=9 {
        set(0x40014004 + n as usize * 8, 5);
        set(PADS + n as usize * 4, 0x30 | 0x02 | if cfg!(feature = "unified") { 0x04 } else { 0 });
    }
    set(SIO + 0x18, POWER_MASK);
    set(SIO + 0x28, POWER_MASK);
    set(0x40014004 + 26 * 8, 31);
    set(PADS + 26 * 4, 0);
    set(0x4000f000, 1);
    while get(0x4000c008) & 1 == 0 {}
    set(0x40008060, 0);
    set(0x40008064, 1 << 8);
    set(0x40008060, 1 << 11);
    set(ADC + 8, 0);
    set(ADC, 1);
    delay_us(100);
}
#[cfg(feature = "gpio-power")]
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn adc_raw() -> u16 {
    set(ADC, 1 | 4);
    let start = get(0x4005400c);
    while get(ADC) & (1 << 8) == 0 {
        if get(0x4005400c).wrapping_sub(start) > 1000 {
            return 0xffff;
        }
    }
    (get(ADC + 4) & 0xfff) as u16
}
#[cfg(feature = "gpio-power")]
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn power_mv() -> u16 {
    protocol::adc_mv(adc_raw())
}
#[cfg(feature = "gpio-power")]
fn power_off() {
    quiet();
    let driven = get(SIO + 0x20) & POWER_MASK != 0;
    set(SIO + 0x18, POWER_MASK);
    if driven {
        set(SIO + 0x24, POWER_MASK);
        return;
    }
    set(SIO + 0x28, POWER_MASK);
}
#[cfg(feature = "gpio-power")]
#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn power_on(startup_min: &mut u16, rise_us: &mut u16) -> bool {
    let initial = power_mv();
    if protocol::rail_on(initial) || initial >= 100 {
        power_off();
        return false;
    }
    *startup_min = 3300;
    *rise_us = 0;
    let start = get(0x4005400c);
    set(SIO + 0x18, POWER_MASK);
    set(SIO + 0x24, POWER_MASK);
    set(SIO + 0x14, POWER_MASK);
    let mut steady = 0u8;
    for _ in 0..80 {
        delay_us(25);
        if get(0x4005400c).wrapping_sub(start) >= 2000 {
            break;
        }
        let mv = power_mv();
        if mv == u16::MAX {
            power_off();
            return false;
        }
        *startup_min = core::cmp::min(*startup_min, mv);
        if protocol::rail_on(mv) {
            steady += 1;
            if steady == 3 {
                *rise_us = get(0x4005400c).wrapping_sub(start).min(0xffff) as u16;
                return true;
            }
        } else {
            steady = 0;
        }
    }
    power_off();
    false
}
#[cfg(feature = "gpio-power")]
fn discharge() -> Option<(u16, u16)> {
    power_off();
    let start = get(0x4005400c);
    loop {
        let mv = power_mv();
        let elapsed = get(0x4005400c).wrapping_sub(start);
        if mv == u16::MAX {
            return None;
        }
        if mv < 100 {
            delay_us(10_000);
            let held = power_mv();
            if held == u16::MAX {
                return None;
            }
            if held < 100 {
                let held_elapsed = get(0x4005400c).wrapping_sub(start);
                return Some((held_elapsed.min(0xffff) as u16, held));
            }
        }
        if elapsed >= 20_000 {
            return None;
        }
        delay_us(25);
    }
}
#[cfg(feature = "gpio-power")]
fn rebound() -> Option<(u16, u16, u16)> {
    set(SIO + 0x28, POWER_MASK);
    let start = get(0x4005400c);
    let mut peak = 0u16;
    let mut at80 = 0u16;
    let mut last = 0u16;
    for i in 0..100 {
        let target = (i + 1) * 1000;
        while get(0x4005400c).wrapping_sub(start) < target {
            core::hint::spin_loop();
        }
        last = power_mv();
        if last == u16::MAX {
            power_off();
            return None;
        }
        peak = core::cmp::max(peak, last);
        if i == 79 {
            at80 = last;
        }
    }
    set(SIO + 0x18, POWER_MASK);
    set(SIO + 0x24, POWER_MASK);
    Some((peak, last, at80))
}
#[cfg(feature = "gpio-power")]
fn end_power() {
    if get(SIO + 0x20) & POWER_MASK != 0 {
        power_off();
        delay_us(100_000);
    }
    set(SIO + 0x28, POWER_MASK);
}
fn read_rom(out: &mut [u16; 2048]) -> bool {
    rom_setup(0);
    for value in out {
        if !target_powered() {
            quiet();
            return false;
        }
        *value = word();
        command(0x06);
        line(C, true);
        delay_us(1);
        line(C, false);
    }
    target_powered()
}

#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn rom_setup(address: u16) {
    command(0x07);
    for _ in 0..8 {
        command(0x06);
    }
    command(0x0f);
    command(0x07);
    set_address(address);
    command(0x07);
}

#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn read_eeprom(out: &mut [u16; protocol::EEPROM_BYTES]) -> bool {
    #[cfg(feature = "eeprom-writer")]
    {
        sequence::eeprom_setup(
            &mut Target,
            protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG),
        );
        return read_eeprom_words(out);
    }
    #[cfg(not(feature = "eeprom-writer"))]
    {
        command(0x05);
        bits(
            u32::from(protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG)),
            14,
        );
        command(0x01);
        for _ in 0..8 {
            command(0x06);
            command(0x00);
        }
        set_address(0);
        read_eeprom_words(out)
    }
}

#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn read_eeprom_words(out: &mut [u16; protocol::EEPROM_BYTES]) -> bool {
    #[cfg(feature = "eeprom-writer")]
    {
        return sequence::read_words_checked(&mut Target, out, |_| target_powered());
    }
    #[cfg(not(feature = "eeprom-writer"))]
    {
        command(0x07);
        command(0x00);
        for value in out {
            if !target_powered() {
                quiet();
                return false;
            }
            *value = word();
            command(0x06);
            line(C, true);
            delay_us(1);
            line(C, false);
            command(0x00);
        }
        target_powered()
    }
}

#[cfg(feature = "eeprom-writer")]
fn eeprom_write_setup() {
    enter_eeprom();
    sequence::eeprom_setup(
        &mut Target,
        protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG),
    );
}

#[cfg(feature = "eeprom-writer")]
fn pulse_erase() {
    sequence::erase_pulse(&mut Target);
}

#[cfg(any(feature = "eeprom-writer", feature = "flash-writer"))]
struct Target;
#[cfg(any(feature = "eeprom-writer", feature = "flash-writer"))]
impl sequence::Pins for Target {
    fn line(&mut self, pin: u32, high: bool) {
        line(pin, high);
    }
    fn delay(&mut self, us: u32) {
        delay_us(us);
    }
    fn data_input(&mut self) {
        data_input();
    }
    fn data_output(&mut self) {
        data_output();
    }
    fn data(&mut self) -> bool {
        get(SIO + 4) & (1 << D) != 0
    }
    fn atomic<F>(&mut self, f: F)
    where
        F: FnOnce(&mut Self),
    {
        cortex_m::interrupt::free(|_| f(self));
    }
}

#[cfg(any(feature = "eeprom-writer", feature = "flash-writer"))]
fn pulse_voltage() -> Option<u16> {
    let mv = power_mv();
    if protocol::rail_on(mv) {
        Some(mv)
    } else {
        None
    }
}

#[cfg(feature = "eeprom-writer")]
fn record_pulse(log: &mut [u16; 258], index: &mut usize, before: u16, after: u16) {
    if *index < 129 {
        log[*index * 2] = before;
        log[*index * 2 + 1] = after;
        *index += 1;
    }
}

#[cfg(any(feature = "eeprom-writer", feature = "flash-writer"))]
fn source_matches(words: &[u16; 128]) -> bool {
    words
        .iter()
        .zip(protocol::EEPROM_SOURCE)
        .all(|(&v, b)| v <= 0xff && v as u8 == b)
}

#[cfg(feature = "eeprom-writer")]
fn erased(words: &[u16; 128]) -> bool {
    words.iter().all(|&v| v == 0xff)
}

#[cfg(feature = "eeprom-writer")]
fn writable(words: &[u16; 128]) -> bool {
    words
        .iter()
        .zip(protocol::EEPROM_SOURCE)
        .all(|(&v, b)| v <= 0xff && (v as u8 & b) == b)
}

#[cfg(feature = "eeprom-writer")]
fn preflight(recovery: bool) -> bool {
    if protocol::sha256_128(&protocol::EEPROM_SOURCE) != protocol::EEPROM_HASH {
        return false;
    }
    if !power_on(&mut 0, &mut 0) {
        return false;
    }
    enter();
    let id = read_id();
    reset_address();
    let cfg = config();
    reset_address();
    let mut info = [0; 16];
    let valid = read_info(&mut info);
    if id != 0x3f1a || !protocol::matches_receiver(&cfg) || !valid || info != protocol::INFO_ROW {
        power_off();
        return false;
    }
    if discharge().is_none() {
        return false;
    }
    if !power_on(&mut 0, &mut 0) {
        return false;
    }
    enter_eeprom();
    let mut bytes = [0; 128];
    if !read_eeprom(&mut bytes) {
        power_off();
        return false;
    }
    let valid = if recovery {
        writable(&bytes)
    } else {
        source_matches(&bytes)
    };
    if !valid {
        power_off();
        return false;
    }
    discharge().is_some()
}

#[cfg(feature = "eeprom-writer")]
fn eeprom_job(recovery: bool, log: &mut [u16; 258], count: &mut usize) -> Result<(), &'static str> {
    if protocol::sha256_128(&protocol::EEPROM_SOURCE) != protocol::EEPROM_HASH {
        return Err("STOP - EEPROM source hash mismatch");
    }
    if !preflight(recovery) {
        return Err("STOP - real EEPROM preflight failed");
    }
    if !recovery {
        if !power_on(&mut 0, &mut 0) {
            return Err("STOP - erase rail did not reach 3000 mV");
        }
        eeprom_write_setup();
        sequence::erase_prepare(&mut Target);
        let before = pulse_voltage().ok_or("STOP - erase voltage invalid before pulse")?;
        pulse_erase();
        let after = pulse_voltage();
        sequence::erase_finish(&mut Target);
        record_pulse(log, count, before, after.unwrap_or(u16::MAX));
        if !after.is_some_and(protocol::rail_on) {
            return Err("STOP - erase voltage invalid after pulse");
        }
        set_address(0);
        let mut bytes = [0; 128];
        if !read_eeprom_words(&mut bytes) {
            return Err("STOP - erase read failed");
        }
        if !erased(&bytes) {
            return Err("STOP - EEPROM erase verify did not return FF");
        }
        if discharge().is_none() {
            return Err("STOP - erase discharge failed");
        }
    }
    if !power_on(&mut 0, &mut 0) {
        return Err("STOP - write rail did not reach 3000 mV");
    }
    eeprom_write_setup();
    let mut failure = None;
    let complete = sequence::write_all(&mut Target, &protocol::EEPROM_SOURCE, |p| {
        let before = match pulse_voltage() {
            Some(v) => v,
            None => {
                failure = Some("STOP - write voltage invalid before pulse");
                return false;
            }
        };
        sequence::program_pulse(p);
        let after = match pulse_voltage() {
            Some(v) => v,
            None => {
                failure = Some("STOP - ADC fault after write pulse");
                return false;
            }
        };
        record_pulse(log, count, before, after);
        if !protocol::rail_on(after) {
            failure = Some("STOP - write voltage invalid after pulse");
            return false;
        }
        true
    });
    if !complete {
        return Err(failure.unwrap_or("STOP - write failed"));
    }
    if discharge().is_none() {
        return Err("STOP - write discharge failed");
    }
    if !power_on(&mut 0, &mut 0) {
        return Err("STOP - verify rail did not reach 3000 mV");
    }
    enter_eeprom();
    let mut bytes = [0; 128];
    if !read_eeprom(&mut bytes) {
        return Err("STOP - EEPROM verify read failed");
    }
    if !source_matches(&bytes) {
        return Err("STOP - EEPROM write verify differs from source");
    }
    if discharge().is_none() {
        return Err("STOP - verify discharge failed");
    }
    Ok(())
}

#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn load_trim() {
    command(0x05);
    bits(
        u32::from(protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG)),
        14,
    );
    command(0x01);
}

#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn advance() {
    #[cfg(feature = "eeprom-writer")]
    {
        sequence::Pins::advance(&mut Target);
        return;
    }
    #[cfg(not(feature = "eeprom-writer"))]
    {
        command(0x06);
        line(C, true);
        delay_us(1);
        line(C, false);
    }
}

fn vendor_program_entry() {
    load_trim();
    for _ in 0..4 {
        command(0x06);
        command(0x00);
    }
    set_address(0);
}

#[cfg_attr(feature = "unified", link_section = ".data")]
#[cfg_attr(feature = "unified", inline(never))]
fn read_info(out: &mut [u16; 16]) -> bool {
    load_trim();
    command(0x0d);
    command(0x07);
    command(0x00);
    for _ in 0..8 {
        command(0x06);
        command(0x00);
    }
    command(0x07);
    set_address(0);
    for _ in 0..8 {
        command(0x07);
        command(0x0f);
        advance();
    }
    set_address(0x68);
    for value in out {
        if !target_powered() {
            quiet();
            return false;
        }
        command(0x07);
        *value = word();
        command(0x0f);
        advance();
    }
    target_powered()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Id,
    Config,
    Rom,
    Addresses,
    DirectRom,
    Diagnostic,
    ProtectedProbe,
    ReceiverRom,
    Eeprom,
    VendorVerify,
    InfoRow,
    #[cfg(feature = "gpio-power")]
    PowerCycles,
    #[cfg(feature = "eeprom-writer")]
    EepromWrite,
    #[cfg(feature = "eeprom-writer")]
    EepromRecover,
    #[cfg(feature = "flash-writer")]
    FlashFinish,
}

fn direct(op: Option<Op>) -> bool {
    matches!(op, Some(Op::DirectRom | Op::ReceiverRom | Op::VendorVerify)) || is_power_cycles(op)
}

fn receiver(op: Option<Op>) -> bool {
    matches!(op, Some(Op::ReceiverRom | Op::VendorVerify)) || is_power_cycles(op)
}

fn is_power_cycles(_op: Option<Op>) -> bool {
    #[cfg(feature = "gpio-power")]
    return _op == Some(Op::PowerCycles);
    #[cfg(not(feature = "gpio-power"))]
    return false;
}

fn is_eeprom_write(_op: Option<Op>) -> bool {
    #[cfg(feature = "eeprom-writer")]
    return matches!(_op, Some(Op::EepromWrite | Op::EepromRecover));
    #[cfg(not(feature = "eeprom-writer"))]
    return false;
}

fn is_flash_write(_op: Option<Op>) -> bool {
    #[cfg(feature = "flash-writer")]
    return _op == Some(Op::FlashFinish);
    #[cfg(not(feature = "flash-writer"))]
    return false;
}

struct Out {
    data: [u8; 256],
    len: usize,
    pos: usize,
}
impl Out {
    fn new() -> Self {
        Self {
            data: [0; 256],
            len: 0,
            pos: 0,
        }
    }
    fn text(&mut self, b: &[u8]) {
        self.data[..b.len()].copy_from_slice(b);
        self.len = b.len();
        self.pos = 0;
    }
    fn error(&mut self, msg: &str) {
        let bytes = msg.as_bytes();
        self.data[..bytes.len()].copy_from_slice(bytes);
        self.data[bytes.len()] = b'\r';
        self.data[bytes.len() + 1] = b'\n';
        self.len = bytes.len() + 2;
        self.pos = 0;
    }
    #[cfg(feature = "flash-writer")]
    fn flash_event(&mut self, event: &flash::Event) {
        match event.kind {
            flash::RAIL => self.words(b"FLASH PREF RAIL ", Some(event.phase as usize), &event.words[..3]),
            flash::ID => self.words(b"FLASH PREF ID ", Some(event.phase as usize), &event.words[..2]),
            flash::CFG => self.words(b"FLASH PREF CFG ", Some(event.phase as usize), &event.words),
            flash::INFO => self.words(b"FLASH PREF INFO ", Some(event.phase as usize), &event.words),
            flash::EEPROM => self.words(b"FLASH PREF EEPROM ", Some(event.phase as usize), &event.words[..3]),
            flash::ROM => self.words(b"FLASH PREF ROM ", Some(event.phase as usize), &event.words[..2]),
            flash::DIFF => self.words(b"FLASH PREF DIFF ", Some(event.phase as usize), &event.words[..3]),
            flash::DISCHARGE => self.words(b"FLASH PREF OFF ", Some(event.phase as usize), &event.words[..2]),
            #[cfg(feature = "selected-writer")]
            flash::HASH => self.words(b"FLASH PREF HASH ", Some(event.phase as usize), &event.words[..2]),
            #[cfg(feature = "selected-writer")]
            flash::CHECK => self.words(b"FLASH PREF CHECK ", Some(event.phase as usize), &event.words[..3]),
            _ => self.text(b"STOP - unknown flash diagnostic\r\n"),
        }
    }
    fn words(&mut self, prefix: &[u8], at: Option<usize>, words: &[u16]) {
        let mut n = 0;
        for b in prefix {
            self.data[n] = *b;
            n += 1;
        }
        if let Some(a) = at {
            for i in 0..4 {
                self.data[n] = b"0123456789ABCDEF"[(a >> (12 - 4 * i)) & 15];
                n += 1;
            }
            self.data[n] = b' ';
            n += 1;
        }
        for v in words {
            for i in 0..4 {
                self.data[n] = b"0123456789ABCDEF"[((*v as usize) >> (12 - 4 * i)) & 15];
                n += 1;
            }
            self.data[n] = b' ';
            n += 1;
        }
        self.data[n] = b'\r';
        n += 1;
        self.data[n] = b'\n';
        n += 1;
        self.len = n;
        self.pos = 0;
    }
    #[cfg(feature = "selected-writer")]
    fn selected_ready(&mut self, hash: &[u8; 32]) {
        let prefix = b"READY - selected ROM writer SHA256 ";
        self.data[..prefix.len()].copy_from_slice(prefix);
        let mut n = prefix.len();
        for &b in hash {
            self.data[n] = b"0123456789abcdef"[usize::from(b >> 4)];
            self.data[n + 1] = b"0123456789abcdef"[usize::from(b & 15)];
            n += 2;
        }
        let suffix = b" ARM-SELECTED-ROM only\r\n";
        self.data[n..n + suffix.len()].copy_from_slice(suffix);
        self.len = n + suffix.len();
        self.pos = 0;
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    quiet();
    #[cfg(feature = "gpio-power")]
    {
        power_off();
        set(SIO + 0x28, POWER_MASK);
    }
    loop {
        core::hint::spin_loop()
    }
}

#[hal::entry]
fn main() -> ! {
    let mut p = hal::pac::Peripherals::take().unwrap();
    let mut wdt = hal::Watchdog::new(p.WATCHDOG);
    let clocks = hal::clocks::init_clocks_and_plls(
        12_000_000,
        p.XOSC,
        p.CLOCKS,
        p.PLL_SYS,
        p.PLL_USB,
        &mut p.RESETS,
        &mut wdt,
    )
    .unwrap();
    let timer = hal::Timer::new(p.TIMER, &mut p.RESETS, &clocks);
    let sio = hal::Sio::new(p.SIO);
    let pins = hal::gpio::Pins::new(p.IO_BANK0, p.PADS_BANK0, sio.gpio_bank0, &mut p.RESETS);
    let _d = pins.gpio2.into_floating_input();
    let _c = pins.gpio3.into_floating_input();
    let _m = pins.gpio4.into_floating_input();
    #[cfg(not(feature = "gpio-power"))]
    let _sense = pins.gpio5.into_pull_down_input();
    #[cfg(feature = "gpio-power")]
    let _sense = pins.gpio5.into_floating_input();
    quiet();
    #[cfg(feature = "gpio-power")]
    power_init();
    let bus = UsbBusAllocator::new(hal::usb::UsbBus::new(
        p.USBCTRL_REGS,
        p.USBCTRL_DPRAM,
        clocks.usb_clock,
        true,
        &mut p.RESETS,
    ));
    let mut serial = SerialPort::new(&bus);
    let mut usb = UsbDeviceBuilder::new(&bus, UsbVidPid(0x1209, 0x0001))
        .strings(&[StringDescriptors::default()
            .manufacturer("Bench")
            .product("Pico ID reader")
            .serial_number("J2ID01")])
        .unwrap()
        .device_class(usbd_serial::USB_CLASS_CDC)
        .max_packet_size_0(64)
        .unwrap()
        .build();
    #[cfg(feature = "unified")]
    {
        unified::run(&mut usb, &mut serial);
    }
    #[cfg(not(feature = "unified"))]
    {
    let mut op: Option<Op> = None;
    let mut ready = false;
    let mut blocked = false;
    let mut done = false;
    let mut started = 0u32;
    let mut last = timer.get_counter_low();
    let mut out = Out::new();
    let mut cfg = [0u16; 8];
    let mut rom = [0u16; 2048];
    let mut eeprom = [0u16; protocol::EEPROM_BYTES];
    let mut info = [0u16; 16];
    let mut chip = 0u16;
    let mut stage = 0usize;
    let mut unlocked = false;
    let mut rom_valid = false;
    let mut eeprom_valid = false;
    let mut info_valid = false;
    #[cfg(feature = "gpio-power")]
    let mut cycle_index = 0usize;
    #[cfg(feature = "gpio-power")]
    let mut cycle_stage = 4usize;
    #[cfg(feature = "gpio-power")]
    let mut min_mv = 0u16;
    #[cfg(feature = "gpio-power")]
    let mut startup_min = 0u16;
    #[cfg(feature = "gpio-power")]
    let mut running_mv = 0u16;
    #[cfg(feature = "gpio-power")]
    let mut off_result = None::<(u16, u16)>;
    #[cfg(feature = "gpio-power")]
    let mut rise_us = 0u16;
    #[cfg(feature = "gpio-power")]
    let mut end_handled = false;
    #[cfg(feature = "eeprom-writer")]
    let mut arm_parser = protocol::ArmParser::new();
    #[cfg(feature = "eeprom-writer")]
    let mut pulse_log = [0u16; 258];
    #[cfg(feature = "eeprom-writer")]
    let mut pulse_count = 0usize;
    #[cfg(feature = "eeprom-writer")]
    let mut job_error = None::<&'static str>;
    #[cfg(feature = "flash-writer")]
    let mut flash_parser = protocol::FlashArmParser::new();
    #[cfg(feature = "flash-writer")]
    let mut flash_state = flash::State::new();
    #[cfg(feature = "flash-writer")]
    let mut flash_scratch = [0u16; 2048];
    #[cfg(feature = "flash-writer")]
    let mut flash_error = None::<&'static str>;
    #[cfg(feature = "flash-writer")]
    let mut flash_diag = 0usize;
    #[cfg(feature = "flash-writer")]
    {
        flash_state.rom_valid = flash::load_image(&mut rom);
    }
    let mut power_lost = false;
    let mut probe_valid = false;
    let mut idx = 0usize;
    let mut status = false;
    let mut rise_seen = false;
    let mut replay_header = false;
    let mut direct_active = false;
    let mut direct_index = 0usize;
    let mut diag = [[0u16; 8]; 4];
    let mut diag_id = 0u16;
    let probes = [0x0000u16, 0x000a, 0x062d, 0x06b8, 0x0000, 0x062d];
    let mut probe_words = [0u16; 6];
    loop {
        usb.poll(&mut [&mut serial]);
        let now = timer.get_counter_low();
        if serial.dtr() {
            let mut req = [0; 8];
            if let Ok(n) = serial.read(&mut req) {
                for b in &req[..n] {
                    #[cfg(feature = "eeprom-writer")]
                    if op.is_none() {
                        if let Some(command) = arm_parser.feed(*b) {
                            match command {
                                protocol::ArmCommand::Write => {
                                    op = Some(Op::EepromWrite);
                                    out.text(b"ARMED - real EEPROM erase, write and verify\r\n");
                                }
                                protocol::ArmCommand::Recover => {
                                    op = Some(Op::EepromRecover);
                                    out.text(b"ARMED - EEPROM recovery write and verify only\r\n");
                                }
                            }
                            }
                        }
                    }
                    #[cfg(feature = "flash-writer")]
                    if op.is_none() || (done && is_flash_write(op) && !cfg!(feature = "selected-writer")) {
                        if let Some(command) = flash_parser.feed(*b) {
                            match command {
                                protocol::FlashArmCommand::Finish if !cfg!(feature = "selected-writer") => op = Some(Op::FlashFinish),
                                protocol::FlashArmCommand::Selected if cfg!(feature = "selected-writer") => op = Some(Op::FlashFinish),
                                _ => continue,
                            }
                            done = false;
                            ready = false;
                            idx = 0;
                            stage = 0;
                            flash_diag = 0;
                            end_handled = false;
                            out.text(b"ARMED - flash writer typed command accepted\r\n");
                        }
                    }
                    #[cfg(not(any(feature = "eeprom-writer", feature = "flash-writer")))]
                    {
                        if *b == b'S' {
                            status = true;
                        }
                        #[cfg(feature = "gpio-power")]
                        if *b == b'G' && op.is_none() && !target_powered() && power_mv() < 100 {
                            op = Some(Op::PowerCycles);
                            out.text(b"ARMED - GP6-9 power test, wiring must be changed first\r\n");
                            continue;
                        }
                        if done
                            && matches!(*b, b'R' | b'D' | b'T' | b'P' | b'F' | b'E' | b'V' | b'L')
                            && !sensed()
                        {
                            op = Some(match *b {
                                b'R' => Op::Rom,
                                b'D' => Op::DirectRom,
                                b'T' => Op::Diagnostic,
                                b'F' => Op::ReceiverRom,
                                b'E' => Op::Eeprom,
                                b'V' => Op::VendorVerify,
                                b'L' => Op::InfoRow,
                                _ => Op::ProtectedProbe,
                            });
                            done = false;
                            ready = false;
                            rise_seen = false;
                            started = 0;
                            idx = 0;
                            stage = 0;
                            direct_active = false;
                            direct_index = 0;
                            unlocked = false;
                            rom_valid = false;
                            eeprom_valid = false;
                            info_valid = false;
                            power_lost = false;
                            probe_valid = false;
                            replay_header = false;
                            blocked = false;
                            out.text(b"ARMED - insert jumper now\r\n");
                            continue;
                        }
                        if op.is_some() {
                            continue;
                        }
                        let chosen = match b {
                            b'I' => Some(Op::Id),
                            b'C' => Some(Op::Config),
                            b'R' => Some(Op::Rom),
                            b'A' => Some(Op::Addresses),
                            b'D' => Some(Op::DirectRom),
                            b'T' => Some(Op::Diagnostic),
                            b'P' => Some(Op::ProtectedProbe),
                            b'F' => Some(Op::ReceiverRom),
                            b'E' => Some(Op::Eeprom),
                            b'V' => Some(Op::VendorVerify),
                            b'L' => Some(Op::InfoRow),
                            _ => None,
                        };
                        if let Some(chosen) = chosen {
                            op = Some(chosen);
                            if sensed() {
                                blocked = true;
                                out.text(b"BLOCKED - open jumper and reset Pico\r\n");
                            } else {
                                out.text(b"ARMED - insert jumper now\r\n");
                            }
                        }
                    }
                }
            }
        }
        if status && out.len == 0 {
            status = false;
            if done && op == Some(Op::Config) {
                if !protocol::configuration_readable(&cfg) {
                    out.words(b"AMBIGUOUS CFG ", None, &cfg);
                } else if op != Some(Op::ReceiverRom) && protocol::locked(&cfg) {
                    out.words(b"LOCKED CFG ", None, &cfg);
                } else {
                    out.words(b"UNLOCKED CFG ", None, &cfg);
                }
            } else if done && (op == Some(Op::Rom) || direct(op)) && rom_valid {
                idx = 0;
                stage = 0;
                replay_header = true;
                out.text(b"REPLAY - previous complete ROM\r\n");
            } else if done && op == Some(Op::Eeprom) && eeprom_valid {
                idx = 0;
                stage = 0;
                replay_header = true;
                out.text(b"REPLAY - previous complete EEPROM\r\n");
            } else {
                let text: &[u8] = match (sensed(), rise_seen, done, op) {
                    (true, true, true, _) => b"GP5 HIGH RISE DONE\r\n",
                    (true, true, false, _) => b"GP5 HIGH RISE BUSY\r\n",
                    (true, false, _, Some(_)) => b"GP5 HIGH ARMED NO RISE\r\n",
                    (true, false, _, None) => b"GP5 HIGH NOT ARMED\r\n",
                    (false, true, true, _) => b"GP5 LOW RISE DONE\r\n",
                    (false, true, false, _) => b"GP5 LOW RISE BUSY\r\n",
                    (false, false, _, Some(_)) => b"GP5 LOW ARMED\r\n",
                    (false, false, _, None) => b"GP5 LOW NOT ARMED\r\n",
                };
                out.text(text);
            }
        }
        if op.is_none() && now.wrapping_sub(last) >= 200_000 && serial.dtr() && out.len == 0 {
            last = now;
            #[cfg(feature = "eeprom-writer")]
            out.text(b"READY - EEPROM writer: ARM-EEPROM-WRITE or ARM-EEPROM-RECOVER only\r\n");
            #[cfg(feature = "selected-writer")]
            out.selected_ready(&protocol::SELECTED_HASH);
            #[cfg(all(feature = "flash-writer", not(feature = "selected-writer")))]
            out.text(b"READY - flash finisher: ARM-FLASH-FINISH only\r\n");
            #[cfg(not(any(feature = "eeprom-writer", feature = "flash-writer")))]
            out.text(b"READY - I ID, C config, R sequential, D direct ROM, A address probe, T diagnostics, P protected probe, F receiver ROM, E EEPROM, V vendor-entry verify, L info row\r\n");
        }
        #[cfg(feature = "gpio-power")]
        if op == Some(Op::PowerCycles) && !done && out.len == 0 {
            if cycle_stage == 4 {
                if !power_on(&mut startup_min, &mut rise_us) {
                    out.text(b"STOP - ADC fault or stock rail did not rise to 3000 mV\r\n");
                    done = true;
                } else {
                    let mut stock_min = 3300u16;
                    let start = get(0x4005400c);
                    while get(0x4005400c).wrapping_sub(start) < 500_000 {
                        let mv = power_mv();
                        if !protocol::rail_on(mv) {
                            power_off();
                            out.words(b"STOP STOCK ", None, &[mv]);
                            done = true;
                            break;
                        }
                        stock_min = core::cmp::min(stock_min, mv);
                        delay_us(1000);
                    }
                    if !done {
                        if discharge().is_none() {
                            out.text(b"STOP - stock rail did not discharge below 100 mV\r\n");
                            done = true;
                        } else {
                            out.words(b"STOCK ", Some(0), &[stock_min, 500]);
                            cycle_stage = 5;
                        }
                    }
                }
            } else if cycle_stage == 5 {
                if let Some((peak, final_mv, at80)) = rebound() {
                    if protocol::rebound_fault(peak, final_mv, at80) {
                        power_off();
                        out.words(b"STOP REBOUND ", None, &[peak, final_mv, at80]);
                        done = true;
                    } else if discharge().is_none() {
                        out.text(b"STOP - rebound rail did not discharge below 100 mV\r\n");
                        done = true;
                    } else {
                        out.words(b"REBOUND ", Some(0), &[peak, final_mv, at80]);
                        cycle_stage = 0;
                    }
                } else {
                    out.text(b"STOP - ADC fault during rebound\r\n");
                    done = true;
                }
            } else if protocol::process_power_cycle(cycle_index, cycle_stage) {
                if cycle_stage == 0 {
                    let mv = power_mv();
                    if mv == u16::MAX || mv >= 100 {
                        power_off();
                        out.words(b"STOP RAIL ", None, &[mv]);
                        done = true;
                    } else if !power_on(&mut startup_min, &mut rise_us) {
                        out.text(b"STOP - target voltage below 3000 mV\r\n");
                        done = true;
                    } else {
                        cycle_stage = 1;
                        min_mv = power_mv();
                        running_mv = min_mv;
                    }
                } else if cycle_stage == 1 {
                    enter();
                    let entry_mv = power_mv();
                    min_mv = core::cmp::min(min_mv, entry_mv);
                    let id = read_id();
                    let id_mv = power_mv();
                    min_mv = core::cmp::min(min_mv, id_mv);
                    reset_address();
                    let current = config();
                    let cfg_mv = power_mv();
                    min_mv = core::cmp::min(min_mv, cfg_mv);
                    reset_address();
                    let mut row = [0; 16];
                    let valid_info = read_info(&mut row);
                    let mv = power_mv();
                    min_mv = core::cmp::min(min_mv, mv);
                    if !protocol::known(id)
                        || !protocol::matches_receiver(&current)
                        || !valid_info
                        || row != protocol::INFO_ROW
                        || !protocol::rail_on(min_mv)
                        || !protocol::rail_on(entry_mv)
                        || !protocol::rail_on(id_mv)
                        || !protocol::rail_on(cfg_mv)
                        || !protocol::rail_on(mv)
                        || !target_powered()
                    {
                        power_off();
                        out.words(
                            b"STOP CYCLE ",
                            Some(cycle_index + 1),
                            &[id, running_mv, entry_mv, min_mv],
                        );
                        done = true;
                    } else {
                        off_result = discharge();
                        if off_result.is_none() {
                            out.words(b"STOP OFF ", Some(cycle_index + 1), &[power_mv()]);
                            done = true;
                            continue;
                        }
                        out.words(
                            b"CYCLE ",
                            Some(cycle_index + 1),
                            &[id, running_mv, entry_mv, min_mv],
                        );
                        cycle_index += 1;
                        cycle_stage = 2;
                    }
                } else if cycle_stage == 2 {
                    if let Some((elapsed, mv)) = off_result.take() {
                        out.words(
                            b"OFF ",
                            Some(cycle_index),
                            &[elapsed, mv, startup_min, rise_us],
                        );
                        cycle_stage = 0;
                    } else {
                        out.text(b"STOP - discharge result missing\r\n");
                        done = true;
                    }
                }
            } else if cycle_stage == 0 {
                if !power_on(&mut startup_min, &mut rise_us) {
                    out.text(b"STOP - full ROM target voltage below 3000 mV\r\n");
                    done = true;
                } else {
                    enter();
                    cycle_stage = 3;
                    min_mv = power_mv();
                }
            } else if cycle_stage == 3 {
                let end = core::cmp::min(direct_index + 8, 2048);
                while direct_index < end {
                    let address = 2047 - direct_index;
                    if direct_index % 8 == 0 {
                        let mv = power_mv();
                        min_mv = core::cmp::min(min_mv, mv);
                        if !protocol::rail_on(mv) || !protocol::rail_on(min_mv) {
                            power_off();
                            out.text(b"STOP - voltage lost during full ROM\r\n");
                            done = true;
                            break;
                        }
                    }
                    rom_setup(address as u16);
                    rom[address] = word();
                    direct_index += 1;
                }
                if direct_index == 2048 && !done {
                    min_mv = core::cmp::min(min_mv, power_mv());
                    if discharge().is_none() {
                        out.text(b"STOP - full ROM rail did not discharge below 100 mV\r\n");
                        done = true;
                        continue;
                    }
                    idx = 0;
                    stage = 0;
                    rom_valid = true;
                    unlocked = true;
                    cfg = protocol::RECEIVER_CONFIG;
                    out.words(b"RECEIVER CFG ", None, &cfg);
                    done = true;
                    ready = true;
                }
            }
        }
        #[cfg(feature = "gpio-power")]
        if done
            && (is_power_cycles(op) || is_eeprom_write(op) || is_flash_write(op))
            && !end_handled
        {
            end_power();
            end_handled = true;
        }
        #[cfg(feature = "eeprom-writer")]
        if is_eeprom_write(op) && !done && out.len == 0 {
            let recovery = op == Some(Op::EepromRecover);
            match eeprom_job(recovery, &mut pulse_log, &mut pulse_count) {
                Ok(()) => job_error = None,
                Err(msg) => job_error = Some(msg),
            }
            power_off();
            done = true;
            ready = true;
            idx = 0;
            stage = 0;
        }
        #[cfg(feature = "eeprom-writer")]
        if ready && done && is_eeprom_write(op) && out.len == 0 {
            if idx < pulse_count {
                out.words(
                    b"PULSE ",
                    Some(idx),
                    &[pulse_log[idx * 2], pulse_log[idx * 2 + 1]],
                );
                idx += 1;
            } else if stage == 0 {
                if let Some(msg) = job_error {
                    out.error(msg);
                } else if op == Some(Op::EepromRecover) {
                    out.text(b"DONE - EEPROM recovery write and verify\r\n");
                } else {
                    out.text(b"DONE - EEPROM real erase, write and verify\r\n");
                }
                stage = 1;
            }
        }
        #[cfg(feature = "flash-writer")]
        if is_flash_write(op) && !done && out.len == 0 {
            #[cfg(feature = "selected-writer")]
            let result = flash::run(&mut rom, &mut flash_scratch, &mut flash_state, job::EepromPolicy::Strict);
            #[cfg(not(feature = "selected-writer"))]
            let result = flash::run(&mut rom, &mut flash_scratch, &mut flash_state);
            match result {
                Ok(()) => flash_error = None,
                Err(msg) => flash_error = Some(msg),
            }
            power_off();
            done = true;
            ready = true;
            idx = 0;
            stage = 0;
        }
        #[cfg(feature = "flash-writer")]
        if ready && done && is_flash_write(op) && out.len == 0 {
            if stage == 0 {
                out.words(b"FLASH STEP ", None, &[flash_state.step as u16]);
                stage = 1;
            } else if stage == 1 && flash_diag < flash_state.diagnostics.len {
                out.flash_event(&flash_state.diagnostics.items[flash_diag]);
                flash_diag += 1;
            } else if stage == 1 && flash_state.post_read {
                out.words(b"FLASH POST CFG ", None, &flash_state.post_cfg);
                stage = 2;
            } else if stage == 2 {
                out.words(b"FLASH POST INFO ", Some(0x68), &flash_state.post_info[..8]);
                stage = 3;
            } else if stage == 3 {
                out.words(b"FLASH POST INFO ", Some(0x70), &flash_state.post_info[8..]);
                stage = 4;
            } else if stage == 4 {
                out.words(b"FLASH BLANK ", None, &[u16::from(flash_state.rom_blank)]);
                stage = 5;
            } else if stage == 5 {
                out.words(
                    b"FLASH ROM STATUS ",
                    None,
                    &[flash_state.rom_kind, flash_state.diff_count],
                );
                stage = 6;
            } else if stage == 6 {
                out.words(b"FLASH CFG ONLY ", None, &[u16::from(flash_state.config_only)]);
                stage = 7;
            } else if stage == 7
                && flash_state.rom_kind == 4
                && !cfg!(feature = "selected-writer")
                && idx < core::cmp::min(flash_state.diff_count as usize, 8)
            {
                out.words(
                    b"FLASH DIFF ",
                    Some(flash_state.diff_addr[idx] as usize),
                    &[flash_state.diff_word[idx]],
                );
                idx += 1;
            } else if stage == 7 && flash_state.rom_kind == 4 {
                idx = 0;
                stage = 8;
            } else if idx < flash_state.count {
                out.words(
                    b"PULSE ",
                    Some(idx),
                    &[flash_state.pulses[idx * 2], flash_state.pulses[idx * 2 + 1]],
                );
                idx += 1;
            } else if stage == 1 || stage == 5 || stage == 6 || stage == 7 || stage == 8 {
                if let Some(msg) = flash_error {
                    out.error(msg);
                } else if flash_state.config_only {
                    out.text(b"DONE - ROM erase had no effect; stock restored\r\n");
                } else if cfg!(feature = "selected-writer") {
                    out.text(b"DONE - selected ROM verified; config/info/EEPROM unchanged\r\n");
                } else {
                    out.text(b"DONE - flash stock restore and verify\r\n");
                }
                stage = 9;
            }
        }
        if op.is_some()
            && !blocked
            && !done
            && !direct_active
            && !is_power_cycles(op)
            && !is_eeprom_write(op)
            && !is_flash_write(op)
        {
            if sensed() {
                if started == 0 {
                    started = now;
                }
                if now.wrapping_sub(started) >= 100 {
                    rise_seen = true;
                    if op == Some(Op::Eeprom) {
                        enter_eeprom();
                        eeprom_valid = read_eeprom(&mut eeprom);
                        power_lost = !eeprom_valid;
                    } else if op == Some(Op::InfoRow) {
                        enter();
                        info_valid = read_info(&mut info);
                        power_lost = !info_valid;
                    } else {
                        enter();
                    }
                    if op == Some(Op::InfoRow) {
                        if !info_valid {
                            out.text(b"STOP - target power lost during info row\r\n");
                        }
                    } else if op == Some(Op::Eeprom) {
                        if eeprom_valid {
                            out.words(
                                b"EEPROM PARAM ",
                                None,
                                &[protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG)],
                            );
                        } else {
                            out.text(b"STOP - target power lost during EEPROM\r\n");
                        }
                    } else if op == Some(Op::Id) {
                        chip = read_id();
                    } else if op == Some(Op::Diagnostic) {
                        diag_id = read_id();
                        reset_address();
                        diag[0] = config();
                        reset_address();
                        diag[1] = config_variant(false, false, false);
                        reset_address();
                        diag[2] = config_variant(true, false, false);
                        reset_address();
                        diag[3] = config_variant(false, false, true);
                    } else if op == Some(Op::Addresses) || op == Some(Op::ProtectedProbe) {
                        cfg = config();
                        if !protocol::configuration_readable(&cfg) {
                            reset_address();
                            cfg = config();
                        }
                        probe_valid = protocol::configuration_readable(&cfg)
                            && (op == Some(Op::ProtectedProbe) || !protocol::locked(&cfg));
                        if probe_valid {
                            for (i, addr) in probes.iter().enumerate() {
                                rom_setup(*addr);
                                probe_words[i] = word();
                                if !target_powered() {
                                    probe_valid = false;
                                    power_lost = true;
                                    quiet();
                                    break;
                                }
                            }
                        }
                    } else {
                        if direct(op) {
                            chip = read_id();
                            reset_address();
                        }
                        cfg = config();
                        let mut read_allowed = true;
                        if receiver(op) {
                            let mut consecutive = usize::from(protocol::matches_receiver(&cfg));
                            let mut stable = if protocol::matches_receiver(&cfg) {
                                cfg
                            } else {
                                [0; 8]
                            };
                            for _ in 0..8 {
                                if consecutive == 2 {
                                    break;
                                }
                                reset_address();
                                cfg = config();
                                if protocol::matches_receiver(&cfg) {
                                    consecutive += 1;
                                } else {
                                    consecutive = 0;
                                }
                                if protocol::matches_receiver(&cfg) {
                                    stable = cfg;
                                }
                            }
                            if protocol::matches_receiver(&stable) {
                                cfg = stable;
                            }
                            read_allowed =
                                protocol::known(chip) && protocol::configuration_readable(&cfg);
                        } else if op == Some(Op::DirectRom) {
                            let mut consecutive = usize::from(protocol::matches_baseline(&cfg));
                            let mut stable = if protocol::stable_configuration(&cfg) {
                                cfg
                            } else {
                                [0; 8]
                            };
                            for _ in 0..8 {
                                if consecutive == 2 {
                                    break;
                                }
                                reset_address();
                                cfg = config();
                                if protocol::matches_baseline(&cfg) {
                                    consecutive += 1;
                                } else {
                                    consecutive = 0;
                                }
                                if protocol::stable_configuration(&cfg) {
                                    stable = cfg;
                                }
                            }
                            read_allowed = consecutive >= 2;
                            if !read_allowed && protocol::stable_configuration(&stable) {
                                cfg = stable;
                                read_allowed = true;
                            }
                        } else if !protocol::configuration_readable(&cfg) {
                            reset_address();
                            cfg = config();
                            if !protocol::configuration_readable(&cfg) {
                                enter();
                                cfg = config();
                            }
                        }
                        unlocked = protocol::configuration_readable(&cfg)
                            && (receiver(op) || !protocol::locked(&cfg))
                            && read_allowed;
                        if unlocked && op == Some(Op::VendorVerify) {
                            vendor_program_entry();
                        }
                        if unlocked && op == Some(Op::Rom) {
                            rom_valid = read_rom(&mut rom);
                            power_lost = !rom_valid;
                        } else if unlocked && direct(op) {
                            direct_active = true;
                            direct_index = 0;
                            idx = 0;
                            out.words(
                                if receiver(op) {
                                    if protocol::matches_receiver(&cfg) {
                                        b"RECEIVER CFG "
                                    } else {
                                        b"RECEIVER UNCONFIRMED CFG "
                                    }
                                } else {
                                    b"UNLOCKED CFG "
                                },
                                None,
                                &cfg,
                            );
                        }
                    }
                    if !direct_active {
                        quiet();
                        done = true;
                        ready = true;
                    }
                    if op == Some(Op::InfoRow) {
                        if info_valid {
                            out.text(b"INFO ROW - read only\r\n");
                        } else {
                            out.text(b"STOP - target power lost during info row\r\n");
                        }
                    } else if op == Some(Op::Eeprom) {
                        if eeprom_valid {
                            out.words(
                                b"EEPROM PARAM ",
                                None,
                                &[protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG)],
                            );
                        } else {
                            out.text(b"STOP - target power lost during EEPROM\r\n");
                        }
                    } else if op == Some(Op::Id) {
                        let prefix: &[u8] = if protocol::known(chip) {
                            b"ID FAMILY 0x"
                        } else {
                            b"ID UNKNOWN 0x"
                        };
                        out.words(prefix, None, &[chip]);
                    } else if op == Some(Op::Diagnostic) {
                        out.words(b"DIAG ID ", None, &[diag_id]);
                    } else if op == Some(Op::Addresses) || op == Some(Op::ProtectedProbe) {
                        if power_lost {
                            out.text(b"STOP - target power lost during address probe\r\n");
                        } else if !probe_valid {
                            out.words(b"BLOCKED CFG ", None, &cfg);
                        } else if op == Some(Op::ProtectedProbe) {
                            out.text(b"PROTECTED PROBE - read only\r\n");
                        } else {
                            out.text(b"ADDR PROBE\r\n");
                        }
                    } else if receiver(op) && !unlocked {
                        out.words(b"RECEIVER MISMATCH CFG ", None, &cfg);
                    } else if op == Some(Op::DirectRom) && !unlocked {
                        if protocol::matches_baseline(&cfg) {
                            out.words(b"BASELINE UNCONFIRMED CFG ", None, &cfg);
                        } else {
                            out.words(b"BASELINE MISMATCH CFG ", None, &cfg);
                        }
                    } else if !protocol::configuration_readable(&cfg) {
                        out.words(b"AMBIGUOUS CFG ", None, &cfg);
                    } else if !receiver(op) && protocol::locked(&cfg) {
                        out.words(b"LOCKED CFG ", None, &cfg);
                    } else if power_lost {
                        out.text(b"STOP - target power lost during ROM\r\n");
                    } else if receiver(op) {
                        out.words(
                            if protocol::matches_receiver(&cfg) {
                                b"RECEIVER CFG "
                            } else {
                                b"RECEIVER UNCONFIRMED CFG "
                            },
                            None,
                            &cfg,
                        );
                    } else if op == Some(Op::Config) || op == Some(Op::DirectRom) {
                        out.words(b"UNLOCKED CFG ", None, &cfg);
                    } else {
                        out.words(b"UNLOCKED CFG ", None, &cfg);
                    }
                    stage = 0;
                }
            } else {
                started = 0;
            }
        }
        if direct_active && direct(op) && !done {
            if !target_powered() {
                direct_active = false;
                quiet();
                done = true;
                ready = true;
                rom_valid = false;
                power_lost = true;
                out.text(b"STOP - target power lost during ROM\r\n");
            } else {
                let end = core::cmp::min(direct_index + 8, 2048);
                while direct_index < end {
                    if !target_powered() {
                        direct_active = false;
                        quiet();
                        done = true;
                        ready = true;
                        rom_valid = false;
                        power_lost = true;
                        out.text(b"STOP - target power lost during ROM\r\n");
                        break;
                    }
                    let address = 2047 - direct_index;
                    rom_setup(address as u16);
                    rom[address] = word();
                    direct_index += 1;
                }
                if direct_index == 2048 && !power_lost {
                    direct_active = false;
                    quiet();
                    done = true;
                    ready = true;
                    rom_valid = target_powered();
                    power_lost = !rom_valid;
                    idx = 0;
                    stage = 0;
                    if power_lost {
                        out.text(b"STOP - target power lost at end of ROM\r\n");
                    }
                }
            }
        }
        if ready && out.len == 0 && (op == Some(Op::Rom) || direct(op)) && unlocked && rom_valid {
            if replay_header {
                out.words(
                    if receiver(op) {
                        if protocol::matches_receiver(&cfg) {
                            b"RECEIVER CFG "
                        } else {
                            b"RECEIVER UNCONFIRMED CFG "
                        }
                    } else {
                        b"UNLOCKED CFG "
                    },
                    None,
                    &cfg,
                );
                replay_header = false;
            } else if idx < 2048 {
                let end = core::cmp::min(idx + 32, 2048);
                out.words(b"ROM ", Some(idx), &rom[idx..end]);
                idx = end;
            } else if stage == 0 {
                out.text(b"DONE - ROM 2048 words\r\n");
                stage = 1;
            }
        }
        if ready && out.len == 0 && op == Some(Op::Eeprom) && eeprom_valid {
            if replay_header {
                out.words(
                    b"EEPROM PARAM ",
                    None,
                    &[protocol::eeprom_parameter(&protocol::RECEIVER_CONFIG)],
                );
                replay_header = false;
            } else if idx < protocol::EEPROM_BYTES {
                let end = core::cmp::min(idx + 16, protocol::EEPROM_BYTES);
                out.words(b"EEPROM ", Some(idx), &eeprom[idx..end]);
                idx = end;
            } else if stage == 0 {
                out.text(b"DONE - EEPROM 128 bytes\r\n");
                stage = 1;
            }
        }
        if ready && out.len == 0 && op == Some(Op::InfoRow) && info_valid {
            if idx < 16 {
                let end = core::cmp::min(idx + 8, 16);
                out.words(b"INFO ", Some(0x68 + idx), &info[idx..end]);
                idx = end;
            } else if stage == 0 {
                out.text(b"DONE - info row\r\n");
                stage = 1;
            }
        }
        if ready
            && out.len == 0
            && (op == Some(Op::Addresses) || op == Some(Op::ProtectedProbe))
            && probe_valid
        {
            if idx < probes.len() {
                out.words(b"ADDR ", Some(probes[idx] as usize), &[probe_words[idx]]);
                idx += 1;
            } else if stage == 0 {
                out.text(if op == Some(Op::ProtectedProbe) {
                    b"DONE - protected probe\r\n"
                } else {
                    b"DONE - direct addresses\r\n"
                });
                stage = 1;
            }
        }
        if ready && out.len == 0 && op == Some(Op::Diagnostic) {
            if idx < 4 {
                out.words(b"DIAG CFG ", Some(idx), &diag[idx]);
                idx += 1;
            } else if stage == 0 {
                out.text(b"DONE - diagnostics\r\n");
                stage = 1;
            }
        }
        if ready
            && out.len == 0
            && op == Some(Op::Config)
            && now.wrapping_sub(last) >= 400_000
            && serial.dtr()
        {
            last = now;
            if !protocol::configuration_readable(&cfg) {
                out.words(b"AMBIGUOUS CFG ", None, &cfg);
            } else if protocol::locked(&cfg) {
                out.words(b"LOCKED CFG ", None, &cfg);
            } else {
                out.words(b"UNLOCKED CFG ", None, &cfg);
            }
        }
        if out.len > 0 && serial.dtr() {
            if let Ok(n) = serial.write(&out.data[out.pos..out.len]) {
                out.pos += n;
                if out.pos == out.len {
                    out.len = 0;
                    out.pos = 0;
                }
            }
        }
    }
}
