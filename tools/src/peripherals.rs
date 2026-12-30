use std::collections::VecDeque;

// In-memory fixtures only. These do not open a serial or GPIO device.
#[derive(Clone)]
pub struct Board {
    pub eeprom: [u8; 128],
    pub touch_count: u16,
    pub touch_latency: u32,
    pub stalled_touch: bool,
    pub scans: u64,
    pub packets: u64,
    pub timer_irqs: u64,
    pub rises: u64,
    pub pins_b: u8,
    pub tx_frames: u64,
    pub tx_fifo: Vec<u8>,
    pub radio: [u8; 128],
    fifo: VecDeque<u8>,
    spi_bits: u8,
    spi_byte: u8,
    spi_reg: u8,
    miso: u8,
    scan_left: u32,
    tmr_phase: u16,
    tmr_pause: u8,
    tc_phase: u16,
    tp_phase: u16,
}

impl Default for Board {
    fn default() -> Self {
        Self {
            eeprom: [0xff; 128],
            touch_count: 2048,
            touch_latency: 12,
            stalled_touch: false,
            scans: 0,
            packets: 0,
            timer_irqs: 0,
            rises: 0,
            pins_b: 0,
            tx_frames: 0,
            tx_fifo: Vec::new(),
            radio: [0; 128],
            fifo: VecDeque::new(),
            spi_bits: 0,
            spi_byte: 0,
            spi_reg: 0,
            miso: 0,
            scan_left: 0,
            tmr_phase: 0,
            tmr_pause: 0,
            tc_phase: 0,
            tp_phase: 0,
        }
    }
}

impl Board {
    pub fn enqueue(&mut self, bytes: &[u8], bad_crc: bool) -> Result<(), String> {
        if !self.fifo.is_empty() || bytes.len() > 255 {
            return Err("invalid or busy mock FIFO".into());
        }
        self.fifo.push_back(bytes.len() as u8);
        self.fifo.extend(bytes);
        self.radio[97] |= 0x40;
        self.radio[96] = if bad_crc { 0x80 } else { 0 };
        Ok(())
    }

    pub fn port(&self, r: &[u8; 512], a: usize) -> u8 {
        let dir = r[a + 128];
        let sample = if a == 5 { self.miso } else { self.pins_b };
        (r[a] & !dir) | (sample & dir)
    }

    // PA4 is active-low select, PA5 clock, PA1 bidirectional data.
    fn port_a(&mut self, r: &[u8; 512], v: u8) -> Result<(), String> {
        let old = r[5];
        if old & 8 == 0 && v & 8 != 0 {
            self.rises += 1;
        }
        if v & 16 != 0 || old & 16 != 0 {
            self.spi_bits = 0;
            self.spi_byte = 0;
            self.miso = 0;
            return Ok(());
        }
        if old & 32 != 0 || v & 32 == 0 {
            return Ok(());
        }
        // The read loop pulses SCK once more after sampling the eighth bit.
        if self.spi_bits == 16 && self.spi_reg & 128 != 0 && r[0x85] & 2 != 0 {
            self.spi_bits += 1;
            self.miso = 0;
            return Ok(());
        }
        if self.spi_bits >= 16 {
            return Err("unexpected extra SPI clocks".into());
        }
        if self.spi_bits < 8 || self.spi_reg & 128 == 0 {
            self.spi_byte = (self.spi_byte << 1) | ((v >> 1) & 1);
        } else {
            self.miso = (self.spi_byte >> 6) & 2;
            self.spi_byte <<= 1;
        }
        self.spi_bits += 1;
        if self.spi_bits == 8 {
            self.spi_reg = self.spi_byte;
            self.spi_byte = match self.spi_reg {
                0xe4 => self.fifo.pop_front().ok_or("read from empty radio FIFO")?,
                addr if addr & 128 != 0 => self.radio[usize::from(addr & 127)],
                _ => 0,
            };
        } else if self.spi_bits == 16 {
            if self.spi_reg & 128 == 0 {
                self.radio[usize::from(self.spi_reg)] = self.spi_byte;
                match self.spi_reg {
                    100 if self.tx_fifo.len() < 256 => self.tx_fifo.push(self.spi_byte),
                    100 => return Err("virtual transmit FIFO overflow".into()),
                    104 if self.spi_byte & 128 != 0 => self.tx_fifo.clear(),
                    105 if self.spi_byte & 128 != 0 => {
                        self.fifo.clear();
                        self.radio[97] &= !0x40;
                    }
                    14 if self.spi_byte & 1 != 0 => self.tx_frames += 1,
                    _ => {}
                }
            } else if self.spi_reg == 0xe4 && self.fifo.is_empty() {
                self.packets += 1;
                self.radio[97] &= !0x40;
            }
        }
        Ok(())
    }

    pub fn write(&mut self, r: &mut [u8; 512], a: usize, mut v: u8) -> Result<(), String> {
        match a {
            1 => {
                self.tmr_phase = 0;
                // The write instruction is advanced afterward, then two cycles are paused.
                self.tmr_pause = 3;
            }
            0x81 => self.tmr_phase = 0,
            5 => self.port_a(r, v)?,
            0x12 if v & 128 != 0 && v & 15 != 4 => {
                return Err(format!("unsupported TC0 mode {v:02X}"));
            }
            0x11 | 0x12 => self.tc_phase = 0,
            0x111 if v & 0x80 != 0 && (v != 0x80 || r[0x112] != 0x41) => {
                return Err(format!("unsupported TP0 mode {v:02X}/{:02X}", r[0x112]));
            }
            0x111 | 0x113 => self.tp_phase = 0,
            0x110 => {
                let slot = self
                    .eeprom
                    .get_mut(usize::from(r[0x10d]))
                    .ok_or("EEPROM address out of bounds")?;
                match v & 15 {
                    0 => {}
                    1 => r[0x10e] = *slot,
                    2 => *slot = r[0x10e],
                    4 => *slot = 0xff,
                    _ => return Err("unmodelled EEPROM operation".into()),
                }
                v &= !15;
            }
            0x195 if v & 0xc0 == 0xc0 => self.scan_left = self.touch_latency,
            0x18e..=0x194 => return Err("flash controller is outside the model".into()),
            _ => {}
        }
        r[a] = v;
        Ok(())
    }

    pub fn advance(&mut self, r: &mut [u8; 512], cycles: u8) {
        // Stock PA2 serial output uses 8-bit TP0, CK0=0101 (Fcpu/8).
        // The ISR reloads PWM0TL and retires the ten-bit transmission.
        if r[0x111] & 0x80 != 0 {
            self.tp_phase += u16::from(cycles);
            while self.tp_phase >= 8 {
                self.tp_phase -= 8;
                r[0x113] = r[0x113].wrapping_add(1);
                if r[0x113] == 0 {
                    r[12] |= 0x10;
                }
            }
        }
        if self.scan_left != 0 && !self.stalled_touch {
            self.scan_left = self.scan_left.saturating_sub(u32::from(cycles));
            if self.scan_left == 0 {
                r[0x195] &= !0x40;
                [r[0x196], r[0x197]] = self.touch_count.to_be_bytes();
                r[0xd] |= 1;
                self.scans += 1;
            }
        }
        let option = r[0x81];
        if option & 32 == 0 {
            let scale = if option & 8 != 0 {
                1
            } else {
                2u16 << (option & 7)
            };
            let paused = cycles.min(self.tmr_pause);
            self.tmr_pause -= paused;
            self.tmr_phase += u16::from(cycles - paused);
            while self.tmr_phase >= scale {
                self.tmr_phase -= scale;
                r[1] = r[1].wrapping_add(1);
                if r[1] == 0 {
                    r[12] |= 1;
                }
            }
        }
        let mode = r[0x12];
        if mode & 0x8f == 0x84 {
            let divisor = 256u16 >> ((mode >> 4) & 7);
            self.tc_phase += u16::from(cycles);
            if self.tc_phase >= divisor {
                self.tc_phase -= divisor;
                let n = u16::from_le_bytes([r[0x11], r[0x14]]).wrapping_add(1);
                [r[0x11], r[0x14]] = n.to_le_bytes();
                if n == 0 {
                    r[12] |= 8;
                    self.timer_irqs += 1;
                }
            }
        }
    }
}

#[test]
fn stock_tp0_preload_expires_after_103_divided_ticks() {
    let mut b = Board::default();
    let mut r = [0; 512];
    r[0x81] = 0x3f;
    b.write(&mut r, 0x112, 0x41).unwrap();
    b.write(&mut r, 0x113, 0x99).unwrap();
    b.write(&mut r, 0x111, 0x80).unwrap();
    for _ in 0..823 {
        b.advance(&mut r, 1);
    }
    assert_eq!((r[0x113], r[12]), (255, 0));
    b.advance(&mut r, 1);
    assert_eq!((r[0x113], r[12]), (0, 0x10));
}

#[test]
fn independent_timer_dividers() {
    let mut b = Board::default();
    let mut r = [0; 512];
    r[0x81] = 1;
    r[1] = 255;
    r[0x12] = 0xf4;
    r[0x11] = 255;
    r[0x14] = 255;
    b.advance(&mut r, 1);
    assert_eq!(r[12], 0);
    b.advance(&mut r, 1);
    assert_eq!(r[12], 8);
    b.advance(&mut r, 2);
    assert_eq!((r[12], r[1], r[0x11], r[0x14]), (9, 0, 1, 0));
}

#[test]
fn tmr0_write_pauses_two_instruction_cycles_after_the_write() {
    let mut b = Board::default();
    let mut r = [0; 512];
    r[0x81] = 8;
    b.write(&mut r, 1, 0x84).unwrap();
    b.advance(&mut r, 1);
    b.advance(&mut r, 1);
    b.advance(&mut r, 1);
    assert_eq!(r[1], 0x84);
    b.advance(&mut r, 1);
    assert_eq!(r[1], 0x85);
}

#[test]
fn touch_conversion_sets_ready_only_when_complete() {
    let mut b = Board {
        touch_count: 0x1234,
        ..Board::default()
    };
    let mut r = [0; 512];
    b.write(&mut r, 0x195, 0xc0).unwrap();
    b.advance(&mut r, 11);
    assert_eq!((r[0x195], r[13], b.scans), (0xc0, 0, 0));
    b.advance(&mut r, 1);
    assert_eq!((r[0x195], r[13], b.scans), (0x80, 1, 1));
    assert_eq!(&r[0x196..=0x197], &[0x12, 0x34]);
}
