#![no_std]
#![no_main]

use rp2040_hal as hal;
use usb_device::{class_prelude::UsbBusAllocator, prelude::*};
use usbd_serial::SerialPort;
use wl2610_pico_programmer::{
    model::*,
    protocol::*,
    sequence::{self, Pins},
};

const SIO: usize = 0xd0000000;
const PADS: usize = 0x4001c004;
const ADC: usize = 0x4004c000;
const POWER: u32 = (1 << 6) | (1 << 7) | (1 << 8) | (1 << 9);
static mut STATE: State = State::new();

fn get(addr: usize) -> u32 {
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}
fn set(addr: usize, val: u32) {
    unsafe { core::ptr::write_volatile(addr as *mut u32, val) }
}
fn line(n: u32, high: bool) {
    set(SIO + if high { 0x14 } else { 0x18 }, 1 << n);
}
fn delay(us: u32) {
    let start = get(0x4005400c);
    while get(0x4005400c).wrapping_sub(start) < us {
        core::hint::spin_loop();
    }
}
fn data_input() {
    set(SIO + 0x28, 1 << sequence::D);
    set(PADS + sequence::D as usize * 4, 0x42 | 0x08);
}
fn data_output() {
    set(PADS + sequence::D as usize * 4, 0x42);
    set(SIO + 0x24, 1 << sequence::D);
}
fn quiet() {
    line(sequence::D, false);
    line(sequence::C, false);
    line(sequence::M, false);
    set(
        SIO + 0x28,
        (1 << sequence::D) | (1 << sequence::C) | (1 << sequence::M),
    );
    for n in [sequence::D, sequence::C, sequence::M] {
        set(PADS + n as usize * 4, 0x42);
    }
}
fn setup() {
    line(sequence::D, false);
    line(sequence::C, false);
    line(sequence::M, false);
    data_output();
    set(SIO + 0x24, (1 << sequence::C) | (1 << sequence::M));
}
fn power_init() {
    for n in 6..=9 {
        set(0x40014004 + n as usize * 8, 5);
        set(PADS + n as usize * 4, 0x30 | 0x02);
    }
    set(SIO + 0x18, POWER);
    set(SIO + 0x28, POWER);
    set(0x40014004 + 26 * 8, 31);
    set(PADS + 26 * 4, 0);
    set(0x4000f000, 1);
    while get(0x4000c008) & 1 == 0 {}
    set(0x40008060, 0);
    set(0x40008064, 1 << 8);
    set(0x40008060, 1 << 11);
    set(ADC + 8, 0);
    set(ADC, 1);
    delay(100);
}
fn adc() -> u16 {
    set(ADC, 1 | 4);
    let start = get(0x4005400c);
    while get(ADC) & (1 << 8) == 0 {
        if get(0x4005400c).wrapping_sub(start) > 1000 {
            return u16::MAX;
        }
    }
    (get(ADC + 4) & 0xfff) as u16
}
fn mv() -> u16 {
    adc_mv(adc())
}
fn power_off() {
    quiet();
    let driven = get(SIO + 0x20) & POWER != 0;
    set(SIO + 0x18, POWER);
    if driven {
        set(SIO + 0x24, POWER);
    } else {
        set(SIO + 0x28, POWER);
    }
}
fn power_on() -> Result<(), &'static str> {
    quiet();
    let initial = mv();
    if initial == u16::MAX || initial >= 100 {
        power_off();
        return Err("STOP - target rail not discharged before power-on");
    }
    let start = get(0x4005400c);
    set(SIO + 0x18, POWER);
    set(SIO + 0x24, POWER);
    set(SIO + 0x14, POWER);
    let mut steady = 0;
    for _ in 0..80 {
        delay(25);
        if get(0x4005400c).wrapping_sub(start) >= 2000 {
            break;
        }
        let value = mv();
        if value == u16::MAX {
            power_off();
            return Err("STOP - ADC fault");
        }
        if rail_on(value) {
            steady += 1;
            if steady == 3 {
                return Ok(());
            }
        } else {
            steady = 0;
        }
    }
    power_off();
    Err("STOP - target rail did not reach 3000-3600 mV")
}
fn discharge() -> Result<(), &'static str> {
    power_off();
    let start = get(0x4005400c);
    loop {
        let value = mv();
        let elapsed = get(0x4005400c).wrapping_sub(start);
        if value == u16::MAX {
            return Err("STOP - ADC fault during discharge");
        }
        if value < 100 {
            delay(10_000);
            let held = mv();
            if held == u16::MAX {
                return Err("STOP - ADC fault during discharge hold");
            }
            if held < 100 {
                return Ok(());
            }
        }
        if elapsed >= 20_000 {
            return Err("STOP - target did not discharge below 100 mV");
        }
        delay(25);
    }
}
fn end_power() {
    power_off();
    delay(100_000);
    set(SIO + 0x28, POWER);
}
fn powered() -> bool {
    rail_on(mv())
}

struct Target {
    pulses: usize,
    min: u16,
    max: u16,
}
impl Pins for Target {
    fn line(&mut self, pin: u32, high: bool) {
        line(pin, high);
    }
    fn delay(&mut self, us: u32) {
        delay(us);
    }
    fn data_input(&mut self) {
        data_input();
    }
    fn data_output(&mut self) {
        data_output();
    }
    fn data(&mut self) -> bool {
        get(SIO + 4) & (1 << sequence::D) != 0
    }
    fn atomic<F: FnOnce(&mut Self)>(&mut self, f: F) {
        cortex_m::interrupt::free(|_| f(self));
    }
}
impl Target {
    fn new() -> Self {
        Self {
            pulses: 0,
            min: u16::MAX,
            max: 0,
        }
    }
    fn begin(&mut self, flash: bool) -> Result<(), &'static str> {
        power_on()?;
        setup();
        if flash {
            sequence::enter_flash(self);
        } else {
            sequence::enter_eeprom(self);
        }
        if powered() {
            Ok(())
        } else {
            power_off();
            Err("STOP - target voltage lost during entry")
        }
    }
    fn end(&mut self) -> Result<(), &'static str> {
        discharge()
    }
    fn pulse(&mut self, erase: bool, wait: u32) -> bool {
        let before = mv();
        if !rail_on(before) {
            power_off();
            return false;
        }
        if erase {
            sequence::erase_pulse(self);
        } else {
            sequence::program_pulse(self, wait);
        }
        let after = mv();
        self.pulses += 1;
        self.min = self.min.min(before).min(after);
        self.max = self.max.max(before).max(after);
        if erase {
            sequence::erase_finish(self);
        } else {
            delay(2);
        }
        if !rail_on(after) {
            power_off();
            return false;
        }
        true
    }
}
impl Device for Target {
    fn id(&mut self) -> Result<u16, &'static str> {
        self.begin(true)?;
        self.command(0x03);
        let id = self.read_word();
        let good = powered();
        self.end()?;
        if good {
            Ok(id)
        } else {
            Err("STOP - ID rail lost")
        }
    }
    fn config(&mut self) -> Result<[u16; 8], &'static str> {
        self.begin(true)?;
        let cfg = sequence::read_config(self);
        let good = powered();
        self.end()?;
        if good {
            Ok(cfg)
        } else {
            Err("STOP - config rail lost")
        }
    }
    fn info(&mut self, trim: u16) -> Result<[u16; 16], &'static str> {
        self.begin(true)?;
        let out = sequence::read_info(self, trim);
        let good = powered();
        self.end()?;
        if good {
            Ok(out)
        } else {
            Err("STOP - info rail lost")
        }
    }
    fn rom(
        &mut self,
        trim: u16,
        ascending: bool,
        out: &mut [u16; ROM_WORDS],
    ) -> Result<(), &'static str> {
        self.begin(true)?;
        sequence::load_trim(self, trim);
        let good = sequence::read_rom(self, out, ascending, powered);
        self.end()?;
        if good {
            Ok(())
        } else {
            Err("STOP - ROM rail lost")
        }
    }
    fn eeprom(&mut self, trim: u16) -> Result<[u8; EEPROM_BYTES], &'static str> {
        self.begin(false)?;
        let out = sequence::read_eeprom(self, trim, powered);
        self.end()?;
        out.ok_or("STOP - EEPROM rail lost or invalid byte")
    }
    fn erase_page(&mut self, trim: u16) -> Result<(), &'static str> {
        self.begin(true)?;
        sequence::load_trim(self, trim);
        self.set_address(0);
        sequence::erase_prepare(self, false);
        if !self.pulse(true, 0) {
            return Err("STOP - page erase pulse rail failed");
        }
        self.end()
    }
    fn erase_rom(&mut self, trim: u16) -> Result<(), &'static str> {
        self.begin(true)?;
        sequence::load_trim(self, trim);
        self.set_address(0);
        sequence::rom_erase_prepare(self);
        if !self.pulse(true, 0) {
            return Err("STOP - ROM erase pulse rail failed");
        }
        self.end()
    }
    fn erase_eeprom(&mut self, trim: u16) -> Result<(), &'static str> {
        self.begin(false)?;
        sequence::eeprom_setup(self, trim);
        sequence::erase_prepare(self, true);
        if !self.pulse(true, 0) {
            return Err("STOP - EEPROM erase pulse rail failed");
        }
        self.end()
    }
    fn info_write(&mut self, trim: u16, info: &[u16; 16]) -> Result<(), &'static str> {
        self.begin(true)?;
        if !sequence::write_info(self, trim, info, |p| p.pulse(false, 25)) {
            return Err("STOP - info write pulse rail failed");
        }
        self.end()
    }
    fn config_write(&mut self, trim: u16, config: &[u16; 8]) -> Result<(), &'static str> {
        self.begin(true)?;
        sequence::load_trim(self, trim);
        if !sequence::write_config(self, config, |p| p.pulse(false, 25)) {
            return Err("STOP - config write pulse rail failed");
        }
        self.end()
    }
    fn rom_write(
        &mut self,
        trim: u16,
        config: &[u16; 8],
        rom: &[u16; ROM_WORDS],
    ) -> Result<(), &'static str> {
        self.begin(true)?;
        sequence::load_trim(self, trim);
        if !sequence::write_rom(self, config, rom, |p| p.pulse(false, 25)) {
            return Err("STOP - ROM write pulse rail failed");
        }
        self.end()
    }
    fn eeprom_write(&mut self, trim: u16, data: &[u8; EEPROM_BYTES]) -> Result<(), &'static str> {
        self.begin(false)?;
        sequence::eeprom_setup(self, trim);
        if !sequence::write_eeprom(self, data, |p| p.pulse(false, 15)) {
            return Err("STOP - EEPROM write pulse rail failed");
        }
        self.end()
    }
}

struct Out {
    data: [u8; 512],
    len: usize,
    pos: usize,
}
impl Out {
    fn new() -> Self {
        Self {
            data: [0; 512],
            len: 0,
            pos: 0,
        }
    }
    fn text(&mut self, s: &[u8]) {
        self.data[..s.len()].copy_from_slice(s);
        self.len = s.len();
        self.pos = 0;
    }
    fn line(&mut self, s: &str) {
        self.text(s.as_bytes());
        self.data[self.len] = b'\r';
        self.data[self.len + 1] = b'\n';
        self.len += 2;
    }
    fn data(&mut self, key: &[u8], offset: usize, data: &[u8]) {
        let mut n = 0;
        for b in b"DATA " {
            self.data[n] = *b;
            n += 1;
        }
        for b in key {
            self.data[n] = *b;
            n += 1;
        }
        self.data[n] = b' ';
        n += 1;
        n += put_hex(&mut self.data[n..], offset as u32, 4);
        self.data[n] = b' ';
        n += 1;
        n += hex(data, &mut self.data[n..]);
        self.data[n] = b' ';
        n += 1;
        n += put_hex(&mut self.data[n..], crc(data), 8);
        self.data[n] = b'\r';
        self.data[n + 1] = b'\n';
        self.len = n + 2;
        self.pos = 0;
    }
}
fn put_hex(out: &mut [u8], v: u32, width: usize) -> usize {
    let raw = v.to_be_bytes();
    let start = 8 - width;
    let mut tmp = [0; 8];
    hex(&raw, &mut tmp);
    out[..width].copy_from_slice(&tmp[start..]);
    width
}
fn key(mask: u8) -> &'static [u8] {
    match mask {
        ID => b"ID",
        CONFIG => b"CONFIG",
        INFO => b"INFO",
        ROM => b"ROM",
        EEPROM => b"EEPROM",
        _ => b"",
    }
}
fn output(out: &mut Out, target: &Target, state: &State) {
    let mut n = 0;
    for b in b"PULSES " {
        out.data[n] = *b;
        n += 1;
    }
    n += put_hex(&mut out.data[n..], target.pulses as u32, 8);
    out.data[n] = b' ';
    n += 1;
    n += put_hex(
        &mut out.data[n..],
        u32::from(if target.pulses == 0 { 0 } else { target.min }),
        4,
    );
    out.data[n] = b' ';
    n += 1;
    n += put_hex(&mut out.data[n..], u32::from(target.max), 4);
    out.data[n] = b' ';
    n += 1;
    n += put_hex(&mut out.data[n..], u32::from(state.step), 4);
    out.data[n] = b'\r';
    out.data[n + 1] = b'\n';
    out.len = n + 2;
    out.pos = 0;
}
fn command(
    line: &[u8],
    target: &mut Target,
    state: &mut State,
) -> Result<Option<u8>, &'static str> {
    let mut parts = line.split(|&b| b == b' ');
    let op = parts.next().unwrap_or(&[]);
    if op == b"SET" {
        let key = parts.next().ok_or("STOP - missing upload key")?;
        let offset = number(parts.next().ok_or("STOP - missing upload offset")?)
            .ok_or("STOP - invalid upload offset")? as usize;
        let raw = parts.next().ok_or("STOP - missing upload bytes")?;
        let crc_text = parts.next().ok_or("STOP - missing upload CRC")?;
        if parts.next().is_some() {
            return Err("STOP - extra upload fields");
        }
        let mut data = [0; 64];
        let len = unhex(raw, &mut data).ok_or("STOP - invalid upload hex")?;
        if number(crc_text) != Some(crate_crc(&data[..len])) {
            return Err("STOP - upload CRC mismatch");
        }
        wl2610_pico_programmer::model::set(state, key, offset, &data[..len])?;
        return Ok(None);
    }
    if op == b"HASH" {
        let key = parts.next().ok_or("STOP - missing hash key")?;
        let raw = parts.next().ok_or("STOP - missing hash")?;
        let mut value = [0; 32];
        if unhex(raw, &mut value) != Some(32) {
            return Err("STOP - invalid hash");
        }
        match key {
            b"BASE-ROM" => state.baseline_hash = Some(value),
            b"NEW-ROM" => state.desired_hash = Some(value),
            _ => return Err("STOP - unknown hash key"),
        }
        return Ok(None);
    }
    if op == b"FLAGS" {
        let flags =
            number(parts.next().ok_or("STOP - missing flags")?).ok_or("STOP - invalid flags")?;
        if flags > 31 {
            return Err("STOP - invalid flags");
        }
        state.flags = flags as u8;
        return Ok(None);
    }
    if op == b"TRIM" {
        let trim =
            number(parts.next().ok_or("STOP - missing trim")?).ok_or("STOP - invalid trim")?;
        if trim & !0x1e00 != 0 {
            return Err("STOP - invalid trim bits");
        }
        state.trim = Some(trim as u16);
        return Ok(None);
    }
    if op == b"RESET" {
        state.reset();
        return Ok(None);
    }
    if op == b"END" {
        end_power();
        return Ok(None);
    }
    if op == b"READ" {
        let region = parts.next().ok_or("STOP - missing read region")?;
        if parts.next().is_some() {
            return Err("STOP - extra read fields");
        }
        let mask = match region {
            b"ID" => ID,
            b"CONFIG" => CONFIG,
            b"INFO" => INFO,
            b"ROM" | b"ROM-UP" => ROM,
            b"EEPROM" => EEPROM,
            _ => return Err("STOP - unknown read region"),
        };
        match mask {
            ID => state.observed.id = target.id()?,
            CONFIG => {
                state.observed.config = target.config()?;
                if let Some(t) = trim(&state.observed.config) {
                    state.trim = Some(t);
                }
            }
            INFO => {
                state.observed.info = target.info(
                    state
                        .trim
                        .ok_or("STOP - read config or supply trim first")?,
                )?
            }
            ROM => target.rom(
                state
                    .trim
                    .ok_or("STOP - read config or supply trim first")?,
                region == b"ROM-UP",
                &mut state.observed.rom,
            )?,
            EEPROM => {
                state.observed.eeprom = target.eeprom(
                    state
                        .trim
                        .ok_or("STOP - read config or supply trim first")?,
                )?
            }
            _ => unreachable!(),
        }
        return Ok(Some(mask));
    }
    if let Some(job) = Job::parse(op) {
        if parts.next().is_some() {
            return Err("STOP - extra arm fields");
        }
        run(target, state, job)?;
        return Ok(None);
    }
    Err("STOP - unknown command; writes require a complete ARM token")
}
fn crate_crc(data: &[u8]) -> u32 {
    crc(data)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    quiet();
    power_off();
    loop {
        core::hint::spin_loop();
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
    let _gp5 = pins.gpio5.into_floating_input();
    quiet();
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
            .manufacturer("Public")
            .product("WL2610 Pico programmer")
            .serial_number("WL2610-PICO")])
        .unwrap()
        .device_class(usbd_serial::USB_CLASS_CDC)
        .max_packet_size_0(64)
        .unwrap()
        .build();
    let mut target = Target::new();
    let state = unsafe { &mut *core::ptr::addr_of_mut!(STATE) };
    let mut out = Out::new();
    let mut line_buf = [0u8; 256];
    let mut line_len = 0;
    let mut last = timer.get_counter_low();
    let mut ready = false;
    let mut released = false;
    let mut stream = 0;
    let mut offset = 0usize;
    let mut stats = false;
    let mut done = false;
    loop {
        usb.poll(&mut [&mut serial]);
        let now = timer.get_counter_low();
        if serial.dtr() {
            released = false;
            if !ready && out.len == 0 {
                out.line("READY - WL2610 Pico programmer");
                ready = true;
            }
            let mut req = [0; 64];
            if let Ok(n) = serial.read(&mut req) {
                for &b in &req[..n] {
                    if b == b'\r' || b == b'\n' {
                        if line_len == 0 {
                            continue;
                        }
                        let line = &line_buf[..line_len];
                        line_len = 0;
                        if line.starts_with(b"ARM-") {
                            target.pulses = 0;
                            target.min = u16::MAX;
                            target.max = 0;
                        }
                        match command(line, &mut target, state) {
                            Ok(Some(mask)) => {
                                stream = mask;
                                offset = 0;
                                done = true;
                                out.line("ACK");
                            }
                            Ok(None) => {
                                if line.starts_with(b"ARM-") {
                                    stats = true;
                                }
                                out.line("ACK");
                            }
                            Err(msg) => {
                                out.line(msg);
                                power_off();
                            }
                        }
                    } else if line_len < line_buf.len() {
                        line_buf[line_len] = b;
                        line_len += 1;
                    } else {
                        line_len = 0;
                        out.line("STOP - command too long");
                    }
                }
            }
        } else {
            ready = false;
            if !released {
                end_power();
                released = true;
            }
        }
        if serial.dtr() && out.len == 0 {
            if stream != 0 {
                if offset < size(stream) {
                    let mut buf = [0; 64];
                    let n = wl2610_pico_programmer::model::get(state, stream, offset, &mut buf);
                    out.data(key(stream), offset, &buf[..n]);
                    offset += n;
                } else {
                    stream = 0;
                    if done {
                        out.line("DONE");
                        done = false;
                    }
                }
            } else if stats {
                output(&mut out, &target, state);
                stats = false;
                done = true;
            } else if done {
                out.line("DONE");
                done = false;
            } else if now.wrapping_sub(last) >= 500_000 {
                last = now;
                out.line("READY - WL2610 Pico programmer");
            }
        }
        if out.len != 0 {
            match serial.write(&out.data[out.pos..out.len]) {
                Ok(n) => {
                    out.pos += n;
                    if out.pos == out.len {
                        out.len = 0;
                        out.pos = 0;
                    }
                }
                Err(usb_device::UsbError::WouldBlock) => {}
                Err(_) => {
                    out.len = 0;
                    out.pos = 0;
                }
            }
        }
    }
}
