use crate::{
    image,
    operations::{self, Command, Mode},
    protocol,
};

pub const TIMEOUT_US: u32 = 15_000_000;
const CHUNK: usize = 64;
type Result<T> = core::result::Result<T, &'static str>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    pub mode: Mode,
    pub target: [u8; 32],
    pub prior: [u8; 32],
}

impl Plan {
    pub fn name(self) -> &'static [u8] {
        match self.mode {
            Mode::Idle => b"CHECK",
            Mode::W => b"SELECTED-ROM",
            Mode::Stock => b"STOCK-ROLLBACK",
            Mode::Preserve => b"SELECTED-ROM-PRESERVE-0040",
            Mode::StockPreserve => b"STOCK-ROLLBACK-PRESERVE-0040",
            _ => unreachable!(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    Command(Command),
    Ack(u16),
    Staged(Plan, u32),
    Armed(Plan),
}

fn unhex<const N: usize>(text: &[u8]) -> Result<[u8; N]> {
    if text.len() != N * 2 {
        return Err("STOP - wrong hex field length");
    }
    let mut bytes = [0; N];
    for (dst, pair) in bytes.iter_mut().zip(text.chunks_exact(2)) {
        *dst = operations::hex(pair).ok_or("STOP - invalid upload hex")? as u8;
    }
    Ok(bytes)
}

// CRC-32/ISO-HDLC over the big-endian byte offset followed by the decoded payload.
pub fn checksum(offset: u16, bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for b in offset
        .to_be_bytes()
        .into_iter()
        .chain(bytes.iter().copied())
    {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb88320 } else { 0 };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn chunk(offset: u16, data: &[u8]) -> String {
        format!(
            "DATA {offset:04X} {} {:08X}",
            hex(data),
            checksum(offset, data)
        )
    }

    fn frames(raw: &[u8], mode: &str) -> Vec<String> {
        let mut frames = vec![format!(
            "BEGIN 4096 {mode} {} {}",
            hex(&protocol::sha256(raw)),
            hex(&protocol::ROM_HASH)
        )];
        frames.extend(
            raw.chunks_exact(CHUNK)
                .enumerate()
                .map(|(i, b)| chunk((i * CHUNK) as u16, b)),
        );
        frames.push("END".to_string());
        frames
    }

    fn valid() -> Vec<u8> {
        let mut raw = image::STOCK.to_vec();
        for i in [0x232, 0x3d2, 0x3dd, 0x3e2, 0x605] {
            raw[i * 2..i * 2 + 2].copy_from_slice(&0x1e4eu16.to_le_bytes());
        }
        raw[0x64e * 2] = 1;
        raw[0x738 * 2] = 1;
        raw
    }

    fn stage(u: &mut Upload, raw: &[u8], mode: &str, words: &mut [u16; 2048]) -> String {
        for (i, frame) in frames(raw, mode).iter().enumerate() {
            let reply = u.handle(frame.as_bytes(), i as u32, words).unwrap();
            if i <= 64 {
                assert_eq!(reply, Reply::Ack((i * 64) as u16));
            } else {
                assert!(matches!(reply, Reply::Staged(_, 65)));
            }
        }
        format!(
            "ARM-{mode} {} {} 00000041",
            hex(&protocol::sha256(raw)),
            hex(&protocol::ROM_HASH)
        )
    }

    #[test]
    fn fragment_upload_checks_crc_sha_and_single_use_arm() {
        assert_eq!(checksum(0x1234, &(0..64).collect::<Vec<u8>>()), 0x6500b13b);
        let raw = valid();
        let mut u = Upload::new();
        let mut words = [0; 2048];
        let arm = stage(&mut u, &raw, "SELECTED-ROM", &mut words);
        assert_eq!(words, [0; 2048]);
        assert!(matches!(
            u.handle(arm.as_bytes(), 66, &mut words),
            Ok(Reply::Armed(_))
        ));
        assert_eq!(image::hash(&words), protocol::sha256(&raw));
        assert!(!u.active());
        assert!(u.handle(arm.as_bytes(), 67, &mut words).is_err());
        let mut changed = raw;
        changed[4094] ^= 1;
        let arm = stage(&mut u, &changed, "SELECTED-ROM-PRESERVE-0040", &mut words);
        assert!(matches!(
            u.handle(arm.as_bytes(), 66, &mut words),
            Ok(Reply::Armed(_))
        ));
        assert_eq!(image::hash(&words), protocol::sha256(&changed));
    }

    #[test]
    fn wrong_length_offset_crc_high_bits_extra_data_or_early_end_discards_session() {
        let frames = frames(&valid(), "SELECTED-ROM");
        let mut invalid = vec![
            (0, frames[0].replace("4096", "4095")),
            (1, frames[2].clone()),
            (2, frames[1].clone()),
            (1, "END".to_string()),
            (1, "DATA 0000 00 00000000".to_string()),
            (1, chunk(0, &[0xff; 64])),
            (1, "ARM-EEPROM-ERASE".to_string()),
            (65, frames[1].clone()),
        ];
        let mut bad_crc = frames[1].clone();
        bad_crc.replace_range(10..12, "ff");
        invalid.push((1, bad_crc));
        for (n, frame) in invalid {
            let mut u = Upload::new();
            let mut words = [0; 2048];
            for line in &frames[..n] {
                u.handle(line.as_bytes(), 0, &mut words).unwrap();
            }
            assert!(u.handle(frame.as_bytes(), 1, &mut words).is_err());
            assert!(!u.active());
            assert!(u.handle(b"END", 2, &mut words).is_err());
            assert_eq!(words, [0; 2048]);
        }
    }

    #[test]
    fn incomplete_stale_wrong_policy_and_modified_staging_fail_closed() {
        let raw = valid();
        for fault in 0..9 {
            let mut u = Upload::new();
            let mut words = [0; 2048];
            let mut arm = stage(&mut u, &raw, "SELECTED-ROM", &mut words);
            let mut now = 66;
            match fault {
                0 => u.clear(),
                1 => {
                    u.handle(b"X", 66, &mut words).unwrap();
                }
                2 => now = 65 + TIMEOUT_US,
                3 => arm = arm.replace("00000041", "00000042"),
                4 => arm = arm.replace("SELECTED-ROM", "SELECTED-ROM-PRESERVE-0040"),
                5 => arm = arm.replace(&hex(&protocol::ROM_HASH), &"0".repeat(64)),
                6 => arm = arm.replace(&hex(&protocol::sha256(&raw)), &"0".repeat(64)),
                7 => u.raw[0] ^= 1,
                _ => arm.push_str(" junk"),
            }
            assert!(u.handle(arm.as_bytes(), now, &mut words).is_err());
            assert!(!u.active());
        }
        let mut u = Upload::new();
        let mut words = [0; 2048];
        let arm = stage(&mut u, &raw, "CHECK", &mut words);
        assert!(u.handle(arm.as_bytes(), 66, &mut words).is_err());
        let arm = stage(&mut u, image::STOCK, "STOCK-ROLLBACK", &mut words);
        assert!(matches!(
            u.handle(arm.as_bytes(), 66, &mut words),
            Ok(Reply::Armed(_))
        ));
        assert_eq!(words, image::stock().unwrap());
    }

    #[test]
    fn end_recomputes_hash_and_requires_layout_even_with_valid_chunks() {
        for bad_layout in [false, true] {
            let mut raw = valid();
            if bad_layout {
                raw[8] ^= 1;
            }
            let mut frames = frames(&raw, "SELECTED-ROM");
            if !bad_layout {
                frames[0] = frames[0].replace(&hex(&protocol::sha256(&raw)), &"0".repeat(64));
            }
            let mut u = Upload::new();
            let mut words = [0; 2048];
            for frame in &frames[..65] {
                u.handle(frame.as_bytes(), 1, &mut words).unwrap();
            }
            assert!(u.handle(b"END", 2, &mut words).is_err());
            assert!(!u.active());
        }
    }
}

pub struct Upload {
    raw: [u8; 4096],
    next: usize,
    plan: Option<Plan>,
    tag: Option<u32>,
    last: u32,
}

impl Upload {
    pub fn new() -> Self {
        Self {
            raw: [0; 4096],
            next: 0,
            plan: None,
            tag: None,
            last: 0,
        }
    }

    pub fn active(&self) -> bool {
        self.plan.is_some()
    }

    pub fn clear(&mut self) {
        if self.active() {
            self.raw.fill(0);
        }
        self.next = 0;
        self.plan = None;
        self.tag = None;
    }

    pub fn expired(&self, now: u32) -> bool {
        self.active() && now.wrapping_sub(self.last) >= TIMEOUT_US
    }

    pub fn handle(&mut self, line: &[u8], now: u32, selected: &mut [u16; 2048]) -> Result<Reply> {
        let result = self.process(line, now, selected);
        if result.is_err() || matches!(result, Ok(Reply::Armed(_) | Reply::Command(_))) {
            self.clear();
        }
        self.last = now;
        result
    }

    fn process(&mut self, line: &[u8], now: u32, selected: &mut [u16; 2048]) -> Result<Reply> {
        if self.expired(now) {
            return Err("STOP - upload expired");
        }
        if line == b"X" {
            return operations::decode(line).map(Reply::Command);
        }
        let mut fields = line.split(|&b| b == b' ');
        let verb = fields.next().unwrap_or_default();
        let mut field = || fields.next().ok_or("STOP - incomplete upload frame");
        match verb {
            b"BEGIN" => {
                if self.active() || field()? != b"4096" {
                    return Err("STOP - unexpected BEGIN or length");
                }
                let mode = match field()? {
                    b"CHECK" => Mode::Idle,
                    b"SELECTED-ROM" => Mode::W,
                    b"SELECTED-ROM-PRESERVE-0040" => Mode::Preserve,
                    b"STOCK-ROLLBACK" => Mode::Stock,
                    b"STOCK-ROLLBACK-PRESERVE-0040" => Mode::StockPreserve,
                    _ => return Err("STOP - invalid upload mode"),
                };
                let target = unhex(field()?)?;
                let prior = unhex(field()?)?;
                if fields.next().is_some() {
                    return Err("STOP - extra BEGIN fields");
                }
                if mode != Mode::Idle
                    && (target == protocol::ROM_HASH)
                        != matches!(mode, Mode::Stock | Mode::StockPreserve)
                {
                    return Err("STOP - stock requires the rollback mode and exact backup");
                }
                self.plan = Some(Plan {
                    mode,
                    target,
                    prior,
                });
                Ok(Reply::Ack(0))
            }
            b"DATA" => {
                if !self.active() || self.tag.is_some() || self.next >= self.raw.len() {
                    return Err("STOP - unexpected DATA");
                }
                let offset = u16::from_be_bytes(unhex(field()?)?);
                if offset as usize != self.next {
                    return Err("STOP - unexpected upload offset");
                }
                let bytes = unhex::<CHUNK>(field()?)?;
                let crc = u32::from_be_bytes(unhex(field()?)?);
                if fields.next().is_some() || crc != checksum(offset, &bytes) {
                    return Err("STOP - invalid DATA frame or CRC");
                }
                if bytes.chunks_exact(2).any(|b| b[1] & 0xc0 != 0) {
                    return Err("STOP - upload exceeds 14 bits");
                }
                self.raw[self.next..self.next + CHUNK].copy_from_slice(&bytes);
                self.next += CHUNK;
                Ok(Reply::Ack(self.next as u16))
            }
            b"END" => {
                if line != b"END" || self.next != self.raw.len() || self.tag.is_some() {
                    return Err("STOP - incomplete or repeated END");
                }
                let plan = self.plan.ok_or("STOP - no upload")?;
                image::selected(&self.raw, &plan.target, &image::stock()?)?;
                if plan.mode == Mode::Idle {
                    // CHECK is a transport test, not an authorization that can be resumed later.
                    self.clear();
                } else {
                    self.tag = Some(now);
                }
                Ok(Reply::Staged(plan, now))
            }
            _ if self.active() => {
                let plan = self.plan.ok_or("STOP - no upload")?;
                if plan.mode == Mode::Idle || verb.strip_prefix(b"ARM-") != Some(plan.name()) {
                    return Err("STOP - wrong operation for staged image");
                }
                let target = unhex::<32>(field()?)?;
                let prior = unhex::<32>(field()?)?;
                let tag = u32::from_be_bytes(unhex(field()?)?);
                if fields.next().is_some()
                    || target != plan.target
                    || prior != plan.prior
                    || self.tag != Some(tag)
                {
                    return Err("STOP - ARM does not match staged image, source or session");
                }
                *selected = image::selected(&self.raw, &plan.target, &image::stock()?)?;
                Ok(Reply::Armed(plan))
            }
            _ => operations::decode(line).map(Reply::Command),
        }
    }
}
