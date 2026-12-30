use crate::peripherals::Board;

const STATUS: usize = 3;
const C: u8 = 1;
const DC: u8 = 2;
const Z: u8 = 4;
const GIE: u8 = 128;
const WORKSPACE: std::ops::RangeInclusive<usize> = 0x61..=0x6b;
const EVENT: usize = 0x61;
pub const REQUEST: usize = 0x62;
const OBSERVED: usize = 0x64;

#[derive(Clone, Copy, PartialEq)]
enum Owner {
    Unrestricted,
    Receiver,
    Gesture,
    Linked,
    Diagnostic,
}

pub fn operand(word: u16) -> Option<usize> {
    matches!(word,0x80..=0xff | 0x180..=0xfff | 0x2000..=0x2fff).then_some(usize::from(word & 127))
}

pub fn validate_layout(stock: &[u16], draft: &[u16]) -> Result<usize, String> {
    let base = virtual_origin(draft)?;
    if stock.len() > 2048 || stock.iter().skip(base).any(|&x| x != 0) {
        return Err("virtual gesture window overlaps nonzero receiver words".into());
    }
    let mut indirect = 0;
    for (pc, &x) in stock.iter().enumerate() {
        if branch_target(x).is_some_and(|dst| dst >= base) {
            return Err(format!(
                "receiver branch at {pc:04X} enters virtual gesture window"
            ));
        }
        if let Some(f) = operand(x) {
            if WORKSPACE.contains(&f) {
                return Err(format!(
                    "receiver word {pc:04X} references gesture RAM {f:02X}"
                ));
            }
            if f == 0 {
                indirect += 1;
            }
        }
    }
    for (pc, &x) in draft.iter().enumerate() {
        if branch_target(x).is_some_and(|dst| dst >= draft.len()) {
            return Err(format!(
                "draft branch at {pc:04X} leaves its virtual window"
            ));
        }
        if let Some(f) = operand(x) {
            let flag_read = f == STATUS && (0x2000..0x2800).contains(&x);
            if !flag_read && !WORKSPACE.contains(&f) {
                return Err(format!(
                    "draft word {pc:04X} references unreserved address {f:02X}"
                ));
            }
        }
    }
    Ok(indirect)
}

// Address translation exists only at instruction fetch. Neither input is rewritten.
fn virtual_origin(draft: &[u16]) -> Result<usize, String> {
    if draft.is_empty() || draft.len() >= 2048 {
        return Err("invalid virtual fragment size".into());
    }
    Ok(2048 - draft.len())
}

fn branch_target(word: u16) -> Option<usize> {
    (0x1000..0x2000)
        .contains(&word)
        .then_some(usize::from(word & 2047))
}

#[derive(Clone)]
pub struct Cpu {
    pub ram: [u8; 512],
    pub board: Board,
    pub pc: usize,
    pub cycles: u64,
    pub interrupts: u64,
    pub seen: [bool; 2048],
    pub indirect_sites: [bool; 2048],
    pub indirect_range: Option<(usize, usize)>,
    pub channel_indices: u8,
    pub peak_depth: usize,
    pub peak_site: Option<usize>,
    pub peak_trace: Vec<usize>,
    guest_base: usize,
    owner: Owner,
    w: u8,
    stack: Vec<usize>,
    sleeping: bool,
    timed: bool,
}

impl Default for Cpu {
    fn default() -> Self {
        let mut ram = [0; 512];
        ram[STATUS] = 0x18;
        ram[0x81] = 0xff;
        ram[0x85] = 0x3f;
        ram[0x86] = 0xff;
        Self {
            ram,
            board: Board::default(),
            pc: 0,
            cycles: 0,
            interrupts: 0,
            seen: [false; 2048],
            indirect_sites: [false; 2048],
            indirect_range: None,
            channel_indices: 0,
            peak_depth: 0,
            peak_site: None,
            peak_trace: Vec::new(),
            guest_base: 2048,
            owner: Owner::Unrestricted,
            w: 0,
            stack: Vec::with_capacity(5),
            sleeping: false,
            timed: false,
        }
    }
}

impl Cpu {
    pub fn machine() -> Self {
        Self {
            timed: true,
            ..Self::default()
        }
    }

    pub fn receiver() -> Self {
        let mut c = Self::machine();
        c.owner = Owner::Receiver;
        c.ram[WORKSPACE].fill(0xa5);
        c
    }

    pub fn linked() -> Self {
        let mut c = Self::machine();
        c.owner = Owner::Linked;
        c.ram[0x61..=0x6f].fill(0xa5);
        c.ram[0x7c..=0x7d].fill(0xa5);
        c
    }

    pub fn full() -> Self {
        let mut c = Self::machine();
        c.owner = Owner::Linked;
        c.ram[0x61..=0x6f].fill(0xa5);
        c.ram[0x7c..=0x7d].fill(0xa5);
        c.ram[0x7f] = 0xa5;
        c.ram[0x41] = 0xa5;
        c.ram[0x4f] = 0xa5;
        c.ram[0x2a..=0x2b].fill(0xa5);
        c.ram[0x50] = 0xa5;
        c
    }

    pub fn diagnostic() -> Self {
        let mut c = Self::machine();
        c.owner = Owner::Diagnostic;
        c.ram[0x61..=0x6f].fill(0xa5);
        c.ram[0x7c..=0x7d].fill(0xa5);
        c
    }

    pub fn asleep(&self) -> bool {
        self.sleeping
    }

    pub fn context(&self) -> (u8, u8, usize) {
        (self.w, self.ram[STATUS], self.stack.len())
    }

    pub fn input_b(&mut self, pins: u8) {
        if (pins ^ self.board.pins_b) & self.ram[0x86] & self.ram[0x8f] != 0 {
            self.ram[12] |= 2;
        }
        self.board.pins_b = pins;
    }

    pub fn event(&mut self, p: &[u16], input: u8) -> Result<u8, String> {
        if self.timed {
            return Err("timed machine requires a stock interrupt image".into());
        }
        self.owner = Owner::Gesture;
        self.ram[EVENT] = input;
        self.ram[STATUS] = 0;
        self.run(p, 0)?;
        Ok(self.ram[REQUEST])
    }

    pub fn observe(&mut self, p: &[u16], level: u8) -> Result<u8, String> {
        self.ram[OBSERVED] = level;
        self.event(p, 2)
    }

    // The host models bank/W/STATUS save and restore. This is not target code.
    pub fn invoke(
        &mut self,
        stock: &[u16],
        draft: &[u16],
        event: u8,
        irq_at: Option<usize>,
    ) -> Result<usize, String> {
        if self.owner != Owner::Receiver || self.sleeping {
            return Err("not an active receiver".into());
        }
        self.guest_base = virtual_origin(draft)?;
        if self.pc >= self.guest_base {
            return Err("caller inside virtual gesture window".into());
        }
        let (w, status, depth) = (self.w, self.ram[STATUS], self.stack.len());
        self.push()?;
        self.advance(2);
        self.owner = Owner::Gesture;
        self.pc = self.guest_base;
        self.ram[STATUS] &= 0x1f;
        self.ram[EVENT] = event;
        let mut ran = 0;
        let mut injected = false;
        for _ in 0..4096 {
            let in_draft = self.owner == Owner::Gesture;
            if in_draft && !injected && irq_at == Some(ran) {
                self.ram[12] |= 1;
                injected = true;
            }
            let prev = self.interrupts;
            let op = if in_draft { draft } else { stock };
            let returning = !in_draft && stock.get(self.pc) == Some(&0x7e);
            self.step(op)?;
            if prev != self.interrupts {
                self.owner = Owner::Receiver;
            } else if returning {
                self.owner = Owner::Gesture;
            } else if in_draft {
                ran += 1;
                if self.stack.len() == depth {
                    self.owner = Owner::Receiver;
                    self.ram[STATUS] = status;
                    self.w = w;
                    return Ok(ran);
                }
            }
        }
        Err("shared-stack invocation timed out".into())
    }

    pub fn shared_event(&mut self, stock: &[u16], draft: &[u16], event: u8) -> Result<u8, String> {
        self.invoke(stock, draft, event, None)?;
        Ok(self.ram[REQUEST])
    }

    pub fn shared_observe(
        &mut self,
        stock: &[u16],
        draft: &[u16],
        level: u8,
    ) -> Result<u8, String> {
        self.ram[OBSERVED] = level;
        self.shared_event(stock, draft, 2)
    }

    fn stress_event(&self, stock: &[u16], draft: &[u16], event: u8) -> Result<usize, String> {
        let mut reference = self.clone();
        let steps = reference.invoke(stock, draft, event, None)?;
        let mut total = 0;
        for bank in 0..4 {
            for at in 0..steps {
                let mut c = self.clone();
                let status = 0x9d | (bank << 5);
                c.ram[STATUS] = status;
                c.w = 0x5a;
                c.invoke(stock, draft, event, Some(at))?;
                if c.pc != self.pc
                    || c.w != 0x5a
                    || c.ram[STATUS] != status
                    || c.stack != self.stack
                    || c.interrupts == self.interrupts
                    || c.ram[WORKSPACE] != reference.ram[WORKSPACE]
                {
                    return Err(format!(
                        "event {event} bank {bank} interrupt at draft step {at} changed context or state"
                    ));
                }
                total += 1;
            }
        }
        Ok(total)
    }

    pub fn stress_context(&self, stock: &[u16], draft: &[u16]) -> Result<usize, String> {
        let mut fixture = self.clone();
        fixture.ram[OBSERVED] = 40;
        let mut trials = fixture.stress_event(stock, draft, 2)?;
        fixture.shared_event(stock, draft, 2)?;
        // Reach each transition by samples, not by seeding the gesture state.
        for (events, tested) in [
            (&[(1, 10), (0, 32)][..], 0),
            (&[(1, 10), (0, 5), (1, 10), (0, 2)][..], 0),
            (&[(1, 49)][..], 1),
            (&[(1, 3)][..], 1),
            (&[(0, 2)][..], 0),
        ] {
            for &(event, count) in events {
                for _ in 0..count {
                    fixture.shared_event(stock, draft, event)?;
                }
            }
            trials += fixture.stress_event(stock, draft, tested)?;
            fixture.shared_event(stock, draft, tested)?;
        }
        Ok(trials)
    }

    pub fn run(&mut self, p: &[u16], entry: usize) -> Result<(), String> {
        self.pc = entry;
        self.w = 0;
        for _ in 0..4096 {
            if self.step(p)? {
                return Ok(());
            }
        }
        Err(format!("routine did not return, PC {:04X}", self.pc))
    }

    fn flag(&mut self, bit: u8, set: bool) {
        self.ram[STATUS] = (self.ram[STATUS] & !bit) | if set { bit } else { 0 };
    }

    fn arithmetic(&mut self, a: u8, b: u8, subtract: bool) -> u8 {
        let (value, overflow) = if subtract {
            a.overflowing_sub(b)
        } else {
            a.overflowing_add(b)
        };
        self.flag(C, overflow != subtract);
        self.flag(
            DC,
            if subtract {
                a & 15 >= b & 15
            } else {
                (a & 15) + (b & 15) > 15
            },
        );
        value
    }

    fn address(&mut self, f: usize) -> Result<usize, String> {
        let s = usize::from(self.ram[STATUS]);
        let a = if f == 0 {
            ((s & 0x80) << 1) | usize::from(self.ram[4])
        } else {
            ((s & 0x60) << 2) | f
        };
        let off = a & 127;
        let result = match off {
            0 | 2..=4 | 10..=12 | 0x70..=0x7f => off,
            1 | 5 | 6 => a & 255,
            0x20..=0x3f if a >= 0x120 => {
                return Err(format!("undocumented GPR bank at {:04X}: {a:03X}", self.pc.wrapping_sub(1) & 2047));
            }
            0x40..=0x6f if a >= 128 => return Err(format!("unmapped RAM {a:03X}")),
            _ => a,
        };
        let site = self.pc.wrapping_sub(1) & 2047;
        if f == 0 {
            self.indirect_sites[site] = true;
            if matches!(self.owner, Owner::Receiver | Owner::Linked | Owner::Diagnostic) && matches!(site, 0x45e | 0x5d7) {
                let index = self.ram[0x3d];
                if index > 2 || result != 0x5e + usize::from(index) {
                    return Err(format!(
                        "invalid channel index {index} or pointer {result:03X} at {site:04X}"
                    ));
                }
                self.channel_indices |= 1 << index;
            }
            let (lo, hi) = self.indirect_range.unwrap_or((result, result));
            self.indirect_range = Some((lo.min(result), hi.max(result)));
        }
        let remote_hook = crate::full::REMOTE.contains(&site) && f != 0
            && matches!(result, 0x4f | 0x62 | 0x63 | 0x65..=0x68 | 0x6f);
        match self.owner {
            Owner::Receiver if WORKSPACE.contains(&result) => {
                return Err(format!(
                    "receiver accessed reserved gesture RAM {result:03X}"
                ));
            }
            Owner::Linked if (0x61..=0x6f).contains(&result) || matches!(result, 0x50 | 0x7c | 0x7d) => {
                if (f == 0 && !(result == 0x50 && site == 0x627)) || (site < 0x64e && !remote_hook && !matches!(site, 0x232 | 0x2b3 | 0x2c2 | 0x2c7 | 0x3d2 | 0x3dd | 0x3e2 | 0x4ec | 0x627)) {
                    return Err(format!("stock accessed reserved linked RAM {result:03X} at {site:04X}"));
                }
            }
            Owner::Linked if matches!(result, 0x2a | 0x2b | 0x4f | 0x41 | 0x7f) && site < 0x64e && site != 0x627 && !(remote_hook && result == 0x4f) => {
                return Err(format!("stock accessed reserved full RAM {result:03X} at {site:04X}"));
            }
            Owner::Diagnostic if (0x61..=0x6f).contains(&result) || matches!(result, 0x7c | 0x7d | 0x7e | 0x7f) => {
                if f == 0 || (site < 0x660 && !matches!(site, 0x232 | 0x3cc)) {
                    return Err(format!("stock accessed reserved diagnostic RAM {result:03X} at {site:04X}"));
                }
            }
            Owner::Gesture if result != STATUS && !WORKSPACE.contains(&result) => {
                return Err(format!("gesture accessed receiver address {result:03X}"));
            }
            _ => {}
        }
        if !self.timed && result < 32 && !matches!(result, 0 | 2 | 3 | 4 | 10) {
            return Err(format!(
                "peripheral {result:03X} unavailable in fragment mode"
            ));
        }
        Ok(result)
    }

    fn read(&self, a: usize) -> u8 {
        match a {
            0 => 0,
            2 => self.pc as u8,
            5 | 6 => self.board.port(&self.ram, a),
            // INTFLAG reads expose only enabled sources (core manual 6.10).
            12 => self.ram[12] & self.ram[11],
            _ => self.ram[a],
        }
    }

    fn write(&mut self, a: usize, v: u8) -> Result<(), String> {
        if matches!(self.owner, Owner::Receiver | Owner::Linked | Owner::Diagnostic) && a == 0x3d && v > 2 {
            return Err(format!("out-of-range receiver channel index {v}"));
        }
        if self.owner == Owner::Diagnostic {
            if a == 2 {
                return Err(format!("diagnostic attempted computed PCL write at {:04X}", self.pc.wrapping_sub(1) & 2047));
            }
            if a == 5 && (v & 8 != 0 || (self.ram[0x85] & 16 == 0 && v & 16 == 0)) {
                return Err(format!("diagnostic activated PA3 or radio select at {:04X}", self.pc.wrapping_sub(1) & 2047));
            }
            if a == 0x85 && v & 8 == 0 {
                return Err("diagnostic made PA3 an output".into());
            }
            if a == 0x85 && v & 16 == 0 && self.ram[5] & 16 == 0 {
                return Err("diagnostic drove PA4/select low".into());
            }
            if a == 0x0b && v != 0 {
                return Err("diagnostic enabled interrupts".into());
            }
            if a == 0x12 && v & 128 != 0 {
                return Err("diagnostic enabled TC0".into());
            }
            if a == 0x110 && v & 15 != 0 {
                return Err("diagnostic accessed EEPROM control".into());
            }
        }
        match a {
            0 => {}
            2 => self.pc = (usize::from(self.ram[10] & 7) << 8) | usize::from(v),
            3 => self.ram[3] = (self.ram[3] & 0x18) | (v & !0x18),
            10 => self.ram[10] = v & 7,
            _ => self.board.write(&mut self.ram, a, v)?,
        }
        Ok(())
    }

    fn push(&mut self) -> Result<(), String> {
        if self.stack.len() >= 5 {
            return Err(format!("stack limit at PC {:04X}", self.pc));
        }
        self.stack.push(self.pc);
        if self.stack.len() > self.peak_depth {
            self.peak_depth = self.stack.len();
            self.peak_site = Some(self.pc);
            self.peak_trace = self.stack.clone();
        }
        Ok(())
    }

    fn advance(&mut self, cost: u8) {
        self.cycles += u64::from(cost);
        if self.timed {
            self.board.advance(&mut self.ram, cost);
        }
    }

    // True means a top-level return in an isolated routine.
    pub fn step(&mut self, p: &[u16]) -> Result<bool, String> {
        if self.timed && self.ram[11] & self.ram[12] & 0x3f != 0 {
            self.sleeping = false;
            if self.ram[11] & GIE != 0 {
                self.push()?;
                self.ram[11] &= !GIE;
                self.pc = 4;
                self.interrupts += 1;
                self.advance(2);
                return Ok(false);
            }
        }
        if self.sleeping {
            return Err("sleeping; no enabled wake event".into());
        }
        let here = self.pc;
        let origin = if self.timed && self.owner == Owner::Gesture {
            self.guest_base
        } else {
            if self.owner == Owner::Receiver && here >= self.guest_base {
                return Err(format!(
                    "stock execution entered virtual window at {here:04X}"
                ));
            }
            0
        };
        let offset = here
            .checked_sub(origin)
            .ok_or("guest fell outside its virtual window")?;
        let x = *p
            .get(offset)
            .ok_or_else(|| format!("PC outside image: {here:04X}"))?;
        if self.owner != Owner::Gesture {
            self.seen[here] = true;
        }
        self.pc = (here + 1) & 2047;
        let k = x as u8;
        let op = x >> 8;
        let mut skip = false;
        let mut cost = 1;
        match x {
            0 => {}
            2 => self.ram[STATUS] |= 0x18,
            6 => {
                self.ram[STATUS] = (self.ram[STATUS] & !8) | 16;
                self.sleeping = true;
            }
            0x7c | 0x7e | 0x3c00..=0x3cff => {
                if op == 0x3c {
                    self.w = k;
                }
                if x == 0x7e {
                    self.ram[11] |= GIE;
                }
                cost = 2;
                match self.stack.pop() {
                    Some(ret) => self.pc = ret,
                    None if !self.timed && x != 0x7e => {
                        self.advance(cost);
                        return Ok(true);
                    }
                    None => return Err(format!("stack underflow at {here:04X}")),
                }
            }
            0x1000..=0x1fff => {
                if x < 0x1800 {
                    self.push()?;
                }
                self.pc = origin + usize::from(x & 2047);
                if self.pc >= 2048 {
                    return Err("virtual branch target overflow".into());
                }
                cost = 2;
            }
            0x2000..=0x2fff => {
                let a = self.address(usize::from(x & 127))?;
                let bit = 1 << ((x >> 7) & 7);
                let v = self.read(a);
                match x >> 10 {
                    8 => skip = v & bit != 0,
                    9 => skip = v & bit == 0,
                    10 => self.write(a, v | bit)?,
                    _ => self.write(a, v & !bit)?,
                }
                if a == 2 && x >= 0x2800 {
                    cost = 2;
                }
            }
            0x3200..=0x32ff => self.w = k,
            0x3400..=0x34ff | 0x3600..=0x36ff | 0x3800..=0x38ff | 0x3a00..=0x3aff => {
                self.w = match op {
                    0x34 => self.w ^ k,
                    0x36 => self.w | k,
                    0x38 => self.arithmetic(self.w, k, false),
                    _ => self.w & k,
                };
                self.flag(Z, self.w == 0);
            }
            0x80..=0xff | 0x180..=0xfff => {
                let a = self.address(usize::from(x & 127))?;
                let r = self.read(a);
                let carry = self.ram[3] & C;
                let result = match op {
                    0 => self.w,
                    1 => 0,
                    2 => !r,
                    3 => r,
                    4 => r & self.w,
                    5 => self.arithmetic(r, self.w, false),
                    6 | 7 => r.wrapping_sub(1),
                    8 | 9 => r.wrapping_add(1),
                    10 => self.arithmetic(r, self.w, true),
                    11 => r ^ self.w,
                    12 => {
                        self.flag(C, r & 128 != 0);
                        (r << 1) | carry
                    }
                    13 => r.rotate_left(4),
                    14 => {
                        self.flag(C, r & 1 != 0);
                        (r >> 1) | (carry << 7)
                    }
                    15 => r | self.w,
                    _ => unreachable!(),
                };
                if x & 128 == 0 {
                    self.w = result;
                } else {
                    self.write(a, result)?;
                    if a == 2 {
                        cost = 2;
                    }
                }
                match op {
                    7 | 9 => skip = result == 0,
                    0 | 12..=14 => {}
                    _ => self.flag(Z, result == 0),
                }
            }
            _ => return Err(format!("unknown word {x:04X} at {here:04X}")),
        }
        if skip {
            self.pc = (self.pc + 1) & 2047;
            cost = 2;
        }
        self.advance(cost);
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ui_program() -> Vec<u16> {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("gestures.asm");
        let source = std::fs::read_to_string(file).unwrap();
        let p = crate::asm::assemble(&source).unwrap();
        validate_layout(&[], &p).unwrap();
        p
    }

    fn ticks(c: &mut Cpu, p: &[u16], event: u8, n: usize) {
        for _ in 0..n {
            c.event(p, event).unwrap();
        }
    }

    fn press(c: &mut Cpu, p: &[u16]) {
        ticks(c, p, 1, 10);
        ticks(c, p, 0, 3);
    }

    #[test]
    fn preset_borrow_and_exact_expiry() {
        let p = ui_program();
        let mut c = Cpu::default();
        c.event(&p, 255).unwrap();
        ticks(&mut c, &p, 0, 3);
        press(&mut c, &p);
        press(&mut c, &p);
        for elapsed in 0..=301u16 {
            let remaining = u16::from_le_bytes([c.ram[0x6a], c.ram[0x6b]]);
            assert_eq!(remaining, 300u16.saturating_sub(elapsed));
            assert_eq!(c.ram[0x66], 0);
            if elapsed >= 299 {
                let mut sample = c.clone();
                press(&mut sample, &p);
                ticks(&mut sample, &p, 0, 30);
                assert_eq!(sample.ram[REQUEST], if elapsed == 299 { 60 } else { 0 });
            }
            ticks(&mut c, &p, 0, 1);
        }
    }

    #[test]
    fn noise_does_not_invent_a_tap_or_duplicate_a_pending_one() {
        let p = ui_program();
        for noise in [1, 2] {
            for pending in [false, true] {
                let mut c = Cpu::default();
                c.event(&p, 255).unwrap();
                ticks(&mut c, &p, 0, 3);
                c.observe(&p, 65).unwrap();
                if pending {
                    press(&mut c, &p);
                }
                ticks(&mut c, &p, 1, noise);
                ticks(&mut c, &p, 0, 29 - noise);
                assert_eq!(c.ram[REQUEST], 65);
                ticks(&mut c, &p, 0, 1);
                let expected = if pending { 0 } else { 65 };
                assert_eq!(c.ram[REQUEST], expected);
                ticks(&mut c, &p, 0, 60);
                assert_eq!(c.ram[REQUEST], expected);
            }
        }
    }

    #[test]
    fn remote_during_debounce_waits_for_release_without_resetting() {
        let p = ui_program();
        for samples in [1, 2] {
            let mut c = Cpu::default();
            c.event(&p, 255).unwrap();
            ticks(&mut c, &p, 0, 3);
            ticks(&mut c, &p, 1, samples);
            assert_eq!(c.observe(&p, 60).unwrap(), 60);
            ticks(&mut c, &p, 1, 60);
            ticks(&mut c, &p, 0, 40);
            assert_eq!((c.ram[REQUEST], c.ram[0x63], c.ram[0x65]), (60, 60, 1));
        }
    }

    #[test]
    fn invalid_observation_and_fault_preserve_private_state() {
        let p = ui_program();
        let mut c = Cpu::default();
        c.event(&p, 255).unwrap();
        ticks(&mut c, &p, 0, 3);
        c.observe(&p, 65).unwrap();
        c.observe(&p, 0).unwrap();
        press(&mut c, &p);
        let before = c.ram;
        for invalid in 91..=255 {
            c.observe(&p, invalid).unwrap();
            for i in WORKSPACE {
                if i != OBSERVED && i != EVENT {
                    assert_eq!(c.ram[i], before[i]);
                }
            }
        }
        ticks(&mut c, &p, 0, 30);
        assert_eq!(c.ram[REQUEST], 65);
        c.event(&p, 0xf0).unwrap();
        let latched = c.ram;
        ticks(&mut c, &p, 1, 100);
        ticks(&mut c, &p, 0, 100);
        assert_eq!(c.observe(&p, 60).unwrap(), 0);
        assert_eq!(c.ram[0x65..=0x6b], latched[0x65..=0x6b]);
    }

    #[test]
    fn touch_logic_ignores_radio_bytes_and_retains_pending_tap() {
        let p = ui_program();
        let mut c = Cpu::default();
        c.event(&p, 255).unwrap();
        for _ in 0..3 {
            c.event(&p, 0).unwrap();
        }
        c.observe(&p, 65).unwrap();
        for _ in 0..10 {
            c.event(&p, 1).unwrap();
        }
        for _ in 0..3 {
            c.event(&p, 0).unwrap();
        }
        let state = c.ram;
        for command in [0x44, 0x45, 0x49, 0xdd, 0xee, 0xfe] {
            assert_eq!(c.event(&p, command).unwrap(), 65);
            assert_eq!(c.ram[REQUEST..], state[REQUEST..]);
        }
        for _ in 0..30 {
            c.event(&p, 0).unwrap();
        }
        assert_eq!(c.ram[REQUEST], 0);
    }

    #[test]
    fn virtual_window_has_real_pc_and_checks_overlap() {
        let mut c = Cpu::receiver();
        c.pc = 0x20;
        let program = [0x1003, 0x1805, 0x3fff, 0x3242, 0x007c, 0x00e2, 0x007c];
        let mut stock = [0; 2048];
        validate_layout(&stock, &program).unwrap();
        assert_eq!(c.shared_event(&stock, &program, 1).unwrap(), 0x42);
        assert_eq!((c.pc, c.peak_depth), (0x20, 2));
        stock[2047] = 0x7c;
        assert!(validate_layout(&stock, &program).is_err());
        stock[2047] = 0;
        stock[8] = 0x1fff;
        assert!(validate_layout(&stock, &program).is_err());
        assert!(validate_layout(&[], &[0x1801]).is_err());
        assert!(c.shared_event(&[], &[0x1801], 0).is_err());
    }
    #[test]
    fn rejects_direct_and_indirect_conflicts() {
        assert!(validate_layout(&[0x0361], &[0x7c]).is_err());
        assert!(validate_layout(&[0x7c], &[0x00a6]).is_err());
        assert!(validate_layout(&[0x7c], &[0x0080]).is_err());
        for op in [0x0300, 0x0080] {
            let mut c = Cpu::receiver();
            c.ram[4] = 0x6b;
            let err = c.step(&[op]).unwrap_err();
            assert!(err.contains("reserved gesture RAM"));
        }
    }

    #[test]
    fn guest_preserves_receiver_context() {
        let mut c = Cpu::receiver();
        c.pc = 42;
        c.ram[STATUS] = 0x7f;
        c.ram[0x26] = 0x55;
        c.w = 17;
        c.push().unwrap();
        let program = [0x0361, 0x00e2, 0x007c];
        assert_eq!(c.shared_event(&[], &program, 84).unwrap(), 84);
        assert_eq!(
            (
                c.pc,
                c.ram[STATUS],
                c.ram[0x26],
                c.w,
                c.stack.as_slice(),
                c.cycles
            ),
            (42, 0x7f, 0x55, 17, &[42][..], 6)
        );
        assert!(c.shared_event(&[], &[0x01a6, 0x007c], 1).is_err());
        assert_eq!(c.ram[0x26], 0x55);
    }
    #[test]
    fn stack_limit_includes_the_wrapper() {
        let mut c = Cpu::receiver();
        for _ in 0..4 {
            c.push().unwrap();
        }
        let err = c.shared_event(&[], &[0x1001, 0x007c], 0).unwrap_err();
        assert!(err.contains("stack limit"));
    }
    #[test]
    fn rejects_unmodelled_instructions_and_unbounded_fragments() {
        for p in [&[0x85u16][..], &[0x1800], &[0x1000], &[0x3201], &[0x3fff]] {
            assert!(Cpu::default().event(p, 0).is_err());
        }
    }
    #[test]
    fn indirect_and_common_ram() {
        let mut c = Cpu::default();
        c.run(
            &[
                0x32a0, 0x84, 0x3256, 0x80, 0x2a83, 0x320, 0xf1, 0x2e83, 0x371, 0xa1, 0x7c,
            ],
            0,
        )
        .unwrap();
        assert_eq!((c.ram[0x20], c.ram[0xa0], c.ram[0x21]), (0, 0x56, 0x56));
    }
    #[test]
    fn flag_preservation_and_wrap() {
        let mut c = Cpu::default();
        c.run(
            &[0x32ff, 0x3801, 0x32ff, 0xa0, 0x9a0, 0x3fff, 0xca0, 0x7c],
            0,
        )
        .unwrap();
        assert_eq!(c.ram[0x20], 1);
        assert_eq!(c.ram[3] & 7, 6);
    }
    #[test]
    fn upper_bank_scratch_must_not_alias_the_radio_counters() {
        let mut c = Cpu::machine();
        c.ram[STATUS] |= 0x40;
        c.ram[0x38] = 4;
        assert!(c.step(&[0x6b8]).unwrap_err().contains("138"));
        assert_eq!(c.ram[0x38], 4);
    }

    #[test]
    fn disabled_phase_edge_is_not_visible_in_the_timer_isr() {
        let mut c = Cpu::machine();
        c.ram[11] = 1;
        c.ram[12] = 5;
        c.step(&[0x30c]).unwrap();
        assert_eq!(c.w, 1);
        c.ram[11] |= 4;
        c.step(&[0, 0x30c]).unwrap();
        assert_eq!(c.w, 5);
    }

    #[test]
    fn masked_interrupt_wake_and_return() {
        let mut c = Cpu::machine();
        let p = [6, 0x320a, 0, 0, 0x2c0c, 0x7e];
        c.ram[11] = 0x81;
        c.step(&p).unwrap();
        assert!(c.sleeping);
        c.ram[12] = 2;
        assert!(c.step(&p).is_err());
        c.ram[12] = 1;
        for _ in 0..4 {
            c.step(&p).unwrap();
        }
        assert_eq!((c.interrupts, c.w, c.pc, c.ram[11]), (1, 10, 2, 0x81));
    }

    #[test]
    fn diagnostic_pa4_latch_precedes_output_direction() {
        let old_order = [0x2a83, 0x2e05, 0x7c];
        let mut old = Cpu::diagnostic();
        old.step(&old_order).unwrap();
        assert!(old.step(&old_order).unwrap_err().contains("PA4/select low"));

        let lost_preload = [0x2a05, 0x2d85, 0x2a83, 0x2e05, 0x7c];
        let mut lost = Cpu::diagnostic();
        for _ in 0..3 {
            lost.step(&lost_preload).unwrap();
        }
        assert!(lost.step(&lost_preload).unwrap_err().contains("PA4/select low"));

        let fixed = [0x2d85, 0x2a05, 0x2a83, 0x2e05, 0x7c];
        let mut c = Cpu::diagnostic();
        for _ in 0..4 {
            c.step(&fixed).unwrap();
            assert_ne!((c.ram[0x85] | c.ram[5]) & 0x10, 0);
        }
        assert_eq!(c.ram[0x85] & 0x10, 0);
        assert_ne!(c.ram[5] & 0x10, 0);
    }
}
