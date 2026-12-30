use crate::{Board, Program};

const STATUS: usize = 3;
const C: u8 = 1;
const DC: u8 = 2;
const Z: u8 = 4;
const GIE: u8 = 128;

#[derive(Clone)]
pub struct Cpu {
    pub ram: [u8; 512],
    pub board: Board,
    pub pc: usize,
    pub cycles: u64,
    pub interrupts: u64,
    pub peak_depth: usize,
    /// Compare against the old assumption that upper-bank RAM aliases lower banks.
    pub legacy_ram_mirror: bool,
    w: u8,
    stack: Vec<usize>,
    sleeping: bool,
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
            peak_depth: 0,
            legacy_ram_mirror: false,
            w: 0,
            stack: Vec::with_capacity(5),
            sleeping: false,
        }
    }
}

impl Cpu {
    fn pending(&self) -> bool {
        self.ram[11] & self.ram[12] & 0x3f != 0
    }

    pub fn waiting(&self) -> bool {
        self.sleeping && !self.pending()
    }

    pub fn input_b(&mut self, pins: u8) {
        if (pins ^ self.board.pins_b) & self.ram[0x86] & self.ram[0x8f] != 0 {
            self.ram[12] |= 2;
        }
        self.board.pins_b = pins;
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

    fn address(&self, f: usize) -> Result<usize, String> {
        let s = usize::from(self.ram[STATUS]);
        let a = if f == 0 {
            ((s & 0x80) << 1) | usize::from(self.ram[4])
        } else {
            ((s & 0x60) << 2) | f
        };
        let off = a & 127;
        let result = match off {
            0 | 2..=4 | 10..=12 | 0x70..=0x7f => off,
            // Hypothesis: these undocumented slots behave like the null register.
            0x20..=0x3f if a >= 256 && !self.legacy_ram_mirror => 0,
            1 | 5 | 6 | 0x20..=0x3f => a & 255,
            0x40..=0x6f if a >= 128 => return Err("unmapped RAM".into()),
            _ => a,
        };
        Ok(result)
    }

    fn read(&self, a: usize) -> u8 {
        match a {
            0 => 0,
            2 => self.pc as u8,
            5 | 6 => self.board.port(&self.ram, a),
            // WL2610G core section 6.10: a read masks, but does not clear, pending flags.
            12 => self.ram[12] & self.ram[11],
            _ => self.ram[a],
        }
    }

    fn write(&mut self, a: usize, v: u8) -> Result<(), String> {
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
            return Err("stack limit exceeded".into());
        }
        self.stack.push(self.pc);
        self.peak_depth = self.peak_depth.max(self.stack.len());
        Ok(())
    }

    fn advance(&mut self, cost: u8) {
        self.cycles += u64::from(cost);
        self.board.advance(&mut self.ram, cost);
    }

    /// Execute one instruction or service one interrupt entry.
    pub fn step(&mut self, p: &Program) -> Result<(), String> {
        if self.pending() {
            self.sleeping = false;
            if self.ram[11] & GIE != 0 {
                self.push()?;
                self.ram[11] &= !GIE;
                self.pc = 4;
                self.interrupts += 1;
                self.advance(2);
                return Ok(());
            }
        }
        if self.sleeping {
            return Err("sleeping; no enabled wake event".into());
        }
        let here = self.pc;
        let x = *p.get(here).ok_or("PC outside image")?;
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
                self.pc = self.stack.pop().ok_or("stack underflow")?;
            }
            0x1000..=0x1fff => {
                if x < 0x1800 {
                    self.push()?;
                }
                self.pc = usize::from(x & 2047);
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
            _ => return Err("unsupported instruction".into()),
        }
        if skip {
            self.pc = (self.pc + 1) & 2047;
            cost = 2;
        }
        self.advance(cost);
        Ok(())
    }
}
