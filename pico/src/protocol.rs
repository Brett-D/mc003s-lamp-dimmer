pub const ROM_WORDS: usize = 2048;
pub const EEPROM_BYTES: usize = 128;
pub const IDS: [u16; 2] = [0x3f1a, 0x3f25];
pub const TESTED_ID: u16 = 0x3f1a;

pub fn known(id: u16) -> bool {
    IDS.contains(&id)
}

pub fn rail_on(mv: u16) -> bool {
    (3000..=3600).contains(&mv)
}

pub fn adc_mv(raw: u16) -> u16 {
    if raw > 4095 {
        u16::MAX
    } else {
        (u32::from(raw) * 3300 / 4096) as u16
    }
}

pub fn rebound_fault(peak: u16, final_mv: u16, at80: u16) -> bool {
    peak > 300 || final_mv > at80.saturating_add(10)
}

pub fn trim(config: &[u16; 8]) -> Option<u16> {
    let mask = 0x1e00;
    let a = config[2] & mask;
    if a == config[7] & mask
        && config.iter().all(|&w| w <= 0x3fff)
        && config.iter().any(|&w| w != 0)
        && config.iter().any(|&w| w != 0x3fff)
    {
        Some(a)
    } else {
        None
    }
}

pub fn parameter(trim: u16) -> u16 {
    !trim & 0x3fff
}

pub fn readable(config: &[u16; 8]) -> bool {
    config.iter().all(|&w| w <= 0x3fff)
        && config.iter().any(|&w| w != 0)
        && config.iter().any(|&w| w != 0x3fff)
}

pub fn protection(config: &[u16; 8]) -> Option<bool> {
    if readable(config) {
        Some(config[7] & 2 != 0)
    } else {
        None
    }
}

pub fn valid_rom(rom: &[u16; ROM_WORDS]) -> bool {
    rom.iter().all(|&w| w <= 0x3fff)
}

pub fn valid_info(info: &[u16; 16]) -> bool {
    info.iter().all(|&w| w <= 0x3fff)
}

pub fn blank_config(config: &[u16; 8]) -> bool {
    config == &[0; 8]
}
pub fn blank_info(info: &[u16; 16]) -> bool {
    info == &[0; 16]
}
pub fn blank_rom(rom: &[u16; ROM_WORDS]) -> bool {
    rom.iter().all(|&w| w == 0)
}
pub fn blank_eeprom(eeprom: &[u8; EEPROM_BYTES]) -> bool {
    eeprom.iter().all(|&b| b == 0xff)
}

pub fn crc(data: &[u8]) -> u32 {
    let mut value = !0u32;
    for &b in data {
        value ^= u32::from(b);
        for _ in 0..8 {
            value = (value >> 1) ^ if value & 1 != 0 { 0xedb88320 } else { 0 };
        }
    }
    !value
}

pub fn hex(data: &[u8], out: &mut [u8]) -> usize {
    const DIGITS: &[u8] = b"0123456789ABCDEF";
    for (i, b) in data.iter().enumerate() {
        out[i * 2] = DIGITS[(b >> 4) as usize];
        out[i * 2 + 1] = DIGITS[(b & 15) as usize];
    }
    data.len() * 2
}

pub fn digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn unhex(text: &[u8], out: &mut [u8]) -> Option<usize> {
    if text.len() % 2 != 0 || text.len() / 2 > out.len() {
        return None;
    }
    for (i, pair) in text.chunks_exact(2).enumerate() {
        out[i] = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(text.len() / 2)
}

pub fn number(text: &[u8]) -> Option<u32> {
    if text.is_empty() || text.len() > 8 {
        return None;
    }
    let mut n = 0;
    for &b in text {
        n = (n << 4) | u32::from(digit(b)?);
    }
    Some(n)
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut pos = 0;
    hash_reader(data.len(), |out| {
        out.copy_from_slice(&data[pos..pos + out.len()]);
        pos += out.len();
    })
}

pub fn sha256_words(words: &[u16]) -> [u8; 32] {
    let mut pos = 0;
    hash_reader(words.len() * 2, |out| {
        for (i, b) in out.chunks_exact_mut(2).enumerate() {
            b.copy_from_slice(&words[pos / 2 + i].to_le_bytes());
        }
        pos += out.len();
    })
}

fn hash_reader(len: usize, mut read: impl FnMut(&mut [u8])) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h = [
        0x6a09e667u32,
        0xbb67ae85,
        0x3c6ef372,
        0xa54ff53a,
        0x510e527f,
        0x9b05688c,
        0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = [0u8; 128];
    let mut pos = 0;
    let mut block = [0u8; 64];
    let process = |h: &mut [u32; 8], block: &[u8]| {
        let mut w = [0u32; 64];
        for (i, b) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (v, x) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *v = v.wrapping_add(x);
        }
    };
    while pos + 64 <= len {
        read(&mut block);
        process(&mut h, &block);
        pos += 64;
    }
    let tail = len - pos;
    read(&mut message[..tail]);
    message[tail] = 0x80;
    let n = if tail < 56 { 64 } else { 128 };
    message[n - 8..n].copy_from_slice(&((len as u64) * 8).to_be_bytes());
    for b in message[..n].chunks_exact(64) {
        process(&mut h, b);
    }
    let mut out = [0; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standard_hash_and_crc() {
        assert_eq!(hex(&sha256(b"abc"), &mut [0; 64]), 64);
        assert_eq!(
            sha256(b"abc"),
            [
                0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
                0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
                0xf2, 0x00, 0x15, 0xad
            ]
        );
        assert_eq!(crc(b"123456789"), 0xcbf43926);
    }
    #[test]
    fn word_hash_matches_little_endian_bytes() {
        let words = [0x1234u16, 0xabcd, 0, 0x3fff, 0x0102];
        let mut raw = [0; 10];
        for (i, w) in words.iter().enumerate() {
            raw[i * 2..i * 2 + 2].copy_from_slice(&w.to_le_bytes());
        }
        assert_eq!(sha256_words(&words), sha256(&raw));
    }
    #[test]
    fn rail_trim_and_protection() {
        assert!(rail_on(3000) && rail_on(3600));
        assert!(!rail_on(2999) && !rail_on(3601) && !rail_on(u16::MAX));
        assert_eq!(adc_mv(4096), u16::MAX);
        assert!(!rebound_fault(300, 90, 80));
        assert!(rebound_fault(301, 90, 80));
        let mut cfg = [1; 8];
        cfg[2] = 0x0400;
        cfg[7] = 0x0402;
        assert_eq!(trim(&cfg), Some(0x0400));
        assert_eq!(protection(&cfg), Some(true));
        cfg[7] = 0x0400;
        assert_eq!(protection(&cfg), Some(false));
        cfg[7] = 0x0800;
        assert_eq!(trim(&cfg), None);
        assert_eq!(protection(&[0; 8]), None);
    }
}
