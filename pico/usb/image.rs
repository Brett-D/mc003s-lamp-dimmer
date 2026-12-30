use crate::protocol;

pub const STOCK: &[u8] = include_bytes!("synthetic-stock.bin");
const EXTENSION: usize = 0x64e;

pub fn words(raw: &[u8], out: &mut [u16; 2048]) -> bool {
    if raw.len() != 4096 {
        return false;
    }
    for (i, b) in raw.chunks_exact(2).enumerate() {
        let w = u16::from_le_bytes([b[0], b[1]]);
        if w > 0x3fff {
            return false;
        }
        out[i] = w;
    }
    true
}

pub fn hash(rom: &[u16; 2048]) -> [u8; 32] {
    let mut raw = [0u8; 4096];
    for (i, word) in rom.iter().enumerate() {
        raw[i * 2..i * 2 + 2].copy_from_slice(&word.to_le_bytes());
    }
    protocol::sha256(&raw)
}

pub fn stock() -> Result<[u16; 2048], &'static str> {
    let mut out = [0; 2048];
    if !words(STOCK, &mut out) || protocol::sha256(STOCK) != protocol::ROM_HASH {
        return Err("STOP - embedded stock backup hash invalid");
    }
    Ok(out)
}

pub fn selected(raw: &[u8], expected: &[u8; 32], stock: &[u16; 2048]) -> Result<[u16; 2048], &'static str> {
    let mut out = [0; 2048];
    if !words(raw, &mut out) {
        return Err("STOP - selected image must be 2048 14-bit words");
    }
    if &protocol::sha256(raw) != expected || &hash(&out) != expected {
        return Err("STOP - selected image hash mismatch");
    }
    if stock[0] != 0x180a || stock[4] != 0x00fe || stock[9] != 0x1a96 || stock[10] != 0x1d92
        || stock[0x194] != 0x3264 || stock[0x1ba] != 0x01c0
        || stock[EXTENSION..].iter().any(|&v| v != 0) {
        return Err("STOP - stock receiver layout invalid");
    }
    if expected == &protocol::ROM_HASH {
        if &out != stock { return Err("STOP - stock rollback target differs from backup"); }
        return Ok(out);
    }
    let mut redirected = false;
    for i in 0..EXTENSION {
        if out[i] == stock[i] { continue; }
        if matches!(i, 0..=0x00a | 0x194..=0x1d2 | 0x296..=0x2ef) {
            return Err("STOP - selected image changes stock vectors, ISR or dimmer");
        }
        let dest = usize::from(out[i] & 0x7ff);
        if out[i] >> 11 != 3 || dest < EXTENSION || out[dest] == 0 {
            return Err("STOP - expected a redirect to populated extension ROM");
        }
        redirected = true;
    }
    if !redirected { return Err("STOP - selected extension has no stock redirect"); }
    Ok(out)
}

pub fn writable(current: u16, expected: u16) -> bool {
    current <= 0x3fff && expected <= 0x3fff && current & expected == current
}

pub fn words_writable(current: &[u16], expected: &[u16]) -> bool {
    current.len() == expected.len() && current.iter().zip(expected).all(|(&a, &b)| writable(a, b))
}
