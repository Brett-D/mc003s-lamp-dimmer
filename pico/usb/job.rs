use crate::{image, protocol};

pub const RAIL: u8 = 1;
pub const ID: u8 = 2;
pub const CFG: u8 = 3;
pub const INFO: u8 = 4;
pub const EEPROM: u8 = 5;
pub const ROM: u8 = 6;
pub const DIFF: u8 = 7;
pub const DISCHARGE: u8 = 8;
pub const HASH: u8 = 9;
pub const CHECK: u8 = 10;
pub const MAX_PULSES: usize = 4200;

#[derive(Clone, Copy)]
pub struct Event {
    pub kind: u8,
    pub phase: u16,
    pub words: [u16; 8],
}

pub struct Diagnostics {
    pub items: [Event; 192],
    pub len: usize,
}

impl Diagnostics {
    fn new() -> Self { Self { items: [Event { kind: 0, phase: 0, words: [0; 8] }; 192], len: 0 } }
    pub fn add(&mut self, kind: u8, phase: u16, words: &[u16]) {
        if self.len == self.items.len() { panic!("diagnostics overflow"); }
        let mut event = Event { kind, phase, words: [0; 8] };
        event.words[..words.len()].copy_from_slice(words);
        self.items[self.len] = event;
        self.len += 1;
    }
}

pub struct State {
    pub step: usize,
    pub rom_valid: bool,
    pub post_read: bool,
    pub post_cfg: [u16; 8],
    pub post_info: [u16; 16],
    pub rom_blank: bool,
    pub rom_kind: u16,
    pub diff_count: u16,
    pub diff_addr: [u16; 8],
    pub diff_word: [u16; 8],
    pub config_only: bool,
    pub diagnostics: Diagnostics,
    pub pulses: [u16; MAX_PULSES * 2],
    pub count: usize,
}

impl State {
    pub fn new() -> Self {
        Self { step: 0, rom_valid: false, post_read: false, post_cfg: [0; 8], post_info: [0; 16],
            rom_blank: false, rom_kind: 0, diff_count: 0, diff_addr: [0; 8], diff_word: [0; 8],
            config_only: false, diagnostics: Diagnostics::new(), pulses: [0; MAX_PULSES * 2], count: 0 }
    }
    pub fn pulse(&mut self, before: u16, after: u16) -> bool {
        if self.count >= MAX_PULSES { return false; }
        self.pulses[self.count * 2] = before;
        self.pulses[self.count * 2 + 1] = after;
        self.count += 1;
        protocol::rail_on(before) && protocol::rail_on(after)
    }
    pub fn hash(&mut self, phase: u16, hash: &[u8; 32]) {
        for (i, part) in hash.chunks_exact(4).enumerate() {
            self.diagnostics.add(HASH, phase + i as u16, &[u16::from_be_bytes([part[0], part[1]]), u16::from_be_bytes([part[2], part[3]])]);
        }
    }
}

pub trait Device {
    fn id(&mut self, phase: u16, s: &mut State) -> Result<u16, &'static str>;
    fn config(&mut self, phase: u16, s: &mut State) -> Result<[u16; 8], &'static str>;
    fn info(&mut self, phase: u16, s: &mut State) -> Result<[u16; 16], &'static str>;
    fn eeprom(&mut self, phase: u16, s: &mut State) -> Result<[u16; 128], &'static str>;
    fn rom(&mut self, phase: u16, s: &mut State, out: &mut [u16; 2048]) -> Result<(), &'static str>;
    fn erase(&mut self, phase: u16, s: &mut State) -> Result<(), &'static str>;
    fn restore_info(&mut self, phase: u16, s: &mut State) -> Result<(), &'static str>;
    fn program(&mut self, phase: u16, s: &mut State, selected: &[u16; 2048], restore_config: bool) -> Result<(), &'static str>;
}

fn id(d: &mut impl Device, phase: u16, s: &mut State) -> Result<(), &'static str> {
    let v = d.id(phase, s)?;
    s.diagnostics.add(ID, phase, &[v, 0x3f1a]);
    if v != 0x3f1a { return Err("STOP - chip ID mismatch"); }
    Ok(())
}

fn config(d: &mut impl Device, phase: u16, s: &mut State) -> Result<[u16; 8], &'static str> {
    let v = d.config(phase, s)?;
    s.diagnostics.add(CFG, phase, &v);
    Ok(v)
}

fn info(d: &mut impl Device, phase: u16, s: &mut State) -> Result<[u16; 16], &'static str> {
    let v = d.info(phase, s)?;
    s.diagnostics.add(INFO, phase, &v[..8]);
    s.diagnostics.add(INFO, phase + 8, &v[8..]);
    Ok(v)
}

fn check_eeprom(v: &[u16; 128], expected: &[u8; 128], phase: u16, s: &mut State) -> Result<(), &'static str> {
    let mut count = 0u16;
    let mut first = 0xffffu16;
    for (i, (&a, &b)) in v.iter().zip(expected).enumerate() {
        if a != u16::from(b) {
            if first == 0xffff { first = i as u16; }
            count += 1;
        }
    }
    s.diagnostics.add(EEPROM, phase, &[count, first, 0]);
    if count != 0 { return Err("STOP - raw EEPROM mismatch"); }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EepromPolicy { Strict, Preserve0040 }

fn eeprom(d: &mut impl Device, phase: u16, s: &mut State, expected: &[u8; 128]) -> Result<(), &'static str> {
    let v = d.eeprom(phase, s)?;
    check_eeprom(&v, expected, phase, s)?;
    if expected != &protocol::EEPROM_SOURCE {
        // Compare the full-width words before converting, then report the raw pass digest.
        s.hash(0x800 + phase * 0x10, &protocol::sha256_128(&v.map(|w| w as u8)));
    }
    Ok(())
}

fn rom(d: &mut impl Device, phase: u16, s: &mut State, scratch: &mut [u16; 2048], stock: &[u16; 2048], selected: &[u16; 2048], from: &[&[u8; 32]]) -> Result<u16, &'static str> {
    d.rom(phase, s, scratch)?;
    let kind = classify(scratch, stock, selected, from);
    let count = scratch.iter().zip(selected).filter(|(a,b)| a != b).count() as u16;
    s.rom_kind = kind;
    s.diff_count = count;
    s.diff_addr = [0xffff; 8];
    s.diff_word = [0; 8];
    let mut n = 0;
    for (i, (&a, &b)) in scratch.iter().zip(selected).enumerate() {
        if a != b {
            if n < 8 { s.diff_addr[n] = i as u16; s.diff_word[n] = a; n += 1; }
            if n == 8 { break; }
        }
    }
    s.diagnostics.add(ROM, phase, &[kind, count]);
    s.hash(0x100 + phase * 0x10, &image::hash(scratch));
    for &addr in &s.diff_addr {
        if addr != 0xffff && count != 0 {
            s.diagnostics.add(DIFF, phase, &[addr, scratch[addr as usize], selected[addr as usize]]);
        }
    }
    Ok(kind)
}

pub fn classify(rom: &[u16; 2048], stock: &[u16; 2048], selected: &[u16; 2048], from: &[&[u8; 32]]) -> u16 {
    if rom.iter().any(|&v| v > 0x3fff) || rom.iter().all(|&v| v == 0x3fff) { 4 }
    else if rom == selected { 2 }
    else if rom == stock { 3 }
    else if rom.iter().all(|&v| v == 0) { 1 }
    else {
        let h = image::hash(rom);
        if h == protocol::KNOWN_PRIOR_HASH || from.contains(&&h) { 5 } else { 4 }
    }
}

fn preservation(d: &mut impl Device, phase: u16, s: &mut State, expected: &[u8; 128]) -> Result<(), &'static str> {
    id(d, phase, s)?;
    if config(d, phase, s)? != protocol::RECEIVER_CONFIG { return Err("STOP - preflight config backup mismatch"); }
    if info(d, phase, s)? != protocol::INFO_ROW { return Err("STOP - preflight info/trim backup mismatch"); }
    eeprom(d, phase, s, expected)
}

pub fn run(d: &mut impl Device, stock: &[u16; 2048], selected: &[u16; 2048], expected: &[u8; 32], from: Option<&[u8; 32]>, scratch: &mut [u16; 2048], s: &mut State) -> Result<(), &'static str> {
    program_image(d, stock, selected, expected, from.as_slice(), scratch, s, EepromPolicy::Strict)
}

pub fn rollback(d: &mut impl Device, embedded_hash: &[u8; 32], from: Option<&[u8; 32]>, scratch: &mut [u16; 2048], s: &mut State, policy: EepromPolicy) -> Result<(), &'static str> {
    let stock = image::stock()?;
    let sources = [embedded_hash, from.unwrap_or(&protocol::KNOWN_PRIOR_HASH)];
    s.rom_valid = true;
    program_image(d, &stock, &stock, &protocol::ROM_HASH, &sources, scratch, s, policy)
}

pub fn program_image(d: &mut impl Device, stock: &[u16; 2048], selected: &[u16; 2048], expected: &[u8; 32], from: &[&[u8; 32]], scratch: &mut [u16; 2048], s: &mut State, policy: EepromPolicy) -> Result<(), &'static str> {
    checked_image(d, stock, selected, expected, from, None, scratch, s, policy)
}

pub fn uploaded(d: &mut impl Device, plan: crate::upload::Plan, selected: &[u16; 2048], scratch: &mut [u16; 2048], s: &mut State) -> Result<(), &'static str> {
    use crate::operations::Mode;
    let policy = match plan.mode {
        Mode::W | Mode::Stock => EepromPolicy::Strict,
        Mode::Preserve | Mode::StockPreserve => EepromPolicy::Preserve0040,
        _ => return Err("STOP - upload is not armed for a ROM job"),
    };
    let stock = image::stock()?;
    if matches!(plan.mode, Mode::Stock | Mode::StockPreserve) != (selected == &stock) {
        return Err("STOP - incorrect rollback target");
    }
    s.rom_valid = true;
    checked_image(d, &stock, selected, &plan.target, &[&plan.prior], Some(&plan.prior), scratch, s, policy)
}

fn checked_image(d: &mut impl Device, stock: &[u16; 2048], selected: &[u16; 2048], expected: &[u8; 32], from: &[&[u8; 32]], required_prior: Option<&[u8; 32]>, scratch: &mut [u16; 2048], s: &mut State, policy: EepromPolicy) -> Result<(), &'static str> {
    s.step = 0;
    if !s.rom_valid { return Err("STOP - selected image not validated"); }
    if &image::hash(selected) != expected { return Err("STOP - selected hash differs from verified pin"); }
    if protocol::sha256_128(&protocol::EEPROM_SOURCE) != protocol::EEPROM_HASH { return Err("STOP - embedded EEPROM backup hash invalid"); }
    let mut raw = protocol::EEPROM_SOURCE;
    if policy == EepromPolicy::Preserve0040 {
        if raw[0x40] != 0xff { return Err("STOP - unexpected EEPROM backup at 0040"); }
        // This is an exact expected image, not a mask: even 0040 must stay fixed on every pass.
        raw[0x40] = 0;
        s.diagnostics.add(CHECK, 0x01, &[0x40, 0xff, 0]);
    }
    preservation(d, 0x10, s, &raw)?;
    let first = rom(d, 0x10, s, scratch, stock, selected, from)?;
    if !matches!(first, 1 | 2 | 3 | 5) { return Err("STOP - preflight ROM is neither stock, selected, known prior nor blank"); }
    let first_hash = image::hash(scratch);
    if required_prior.is_some_and(|pin| *pin != first_hash) {
        return Err("STOP - installed ROM does not match explicit prior SHA256");
    }
    preservation(d, 0x11, s, &raw)?;
    let second = rom(d, 0x11, s, scratch, stock, selected, from)?;
    if second != first || image::hash(scratch) != first_hash || !matches!(second, 1 | 2 | 3 | 5) { return Err("STOP - preflight ROM is unstable or unknown"); }
    s.step = 1;
    let mut restore_config = false;
    if matches!(first, 3 | 5) {
        d.erase(0x20, s)?;
        s.step = 2;
        let cfg = config(d, 0x30, s)?;
        s.post_cfg = cfg;
        s.post_read = true;
        if cfg != protocol::RECEIVER_CONFIG {
            if !image::words_writable(&cfg, &protocol::RECEIVER_CONFIG) { return Err("STOP - post-erase config changed outside backup; no program"); }
            restore_config = true;
        }
        let row = info(d, 0x30, s)?;
        s.post_info = row;
        eeprom(d, 0x30, s, &raw)?;
        if row != protocol::INFO_ROW {
            if !image::words_writable(&row, &protocol::INFO_ROW) { return Err("STOP - post-erase info changed outside backup; no program"); }
            s.diagnostics.add(CHECK, 0x40, &[2, 0, 0]);
            d.restore_info(0x40, s)?;
            if info(d, 0x42, s)? != protocol::INFO_ROW { return Err("STOP - info restoration mismatch; no program"); }
            let cfg = config(d, 0x42, s)?;
            if cfg != protocol::RECEIVER_CONFIG && !image::words_writable(&cfg, &protocol::RECEIVER_CONFIG) { return Err("STOP - config changed during info restoration; no program"); }
            restore_config = cfg != protocol::RECEIVER_CONFIG;
        }
        if row != protocol::INFO_ROW { eeprom(d, 0x42, s, &raw)?; }
        let kind = rom(d, 0x30, s, scratch, stock, selected, from)?;
        s.rom_blank = kind == 1;
        if !s.rom_blank { return Err("STOP - post-erase ROM is not blank; no retry"); }
        s.diagnostics.add(CHECK, 0x30, &[1, u16::from(restore_config), 0]);
        s.step = 3;
    }
    if first != 2 {
        s.diagnostics.add(CHECK, 0x50, &[3, u16::from(restore_config), 0]);
        d.program(0x50, s, selected, restore_config)?;
        s.step = 4;
    } else {
        s.step = 4;
        s.diagnostics.add(CHECK, 0x50, &[2, 0, 0]);
    }
    id(d, 0x60, s)?;
    if config(d, 0x60, s)? != protocol::RECEIVER_CONFIG { return Err("STOP - final config backup mismatch"); }
    if info(d, 0x60, s)? != protocol::INFO_ROW { return Err("STOP - final info/trim backup mismatch"); }
    eeprom(d, 0x60, s, &raw)?;
    if rom(d, 0x60, s, scratch, stock, selected, from)? != 2 || scratch != selected { return Err("STOP - final selected ROM mismatch"); }
    s.step = 5;
    Ok(())
}
