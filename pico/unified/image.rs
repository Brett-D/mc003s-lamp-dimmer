use crate::protocol;

#[cfg(feature = "selected-writer")]
pub const STOCK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/stock.bin"));
#[cfg(not(feature = "selected-writer"))]
pub const STOCK: &[u8] = &synthetic_stock_bytes();
#[cfg(not(feature = "selected-writer"))]
const fn synthetic_stock_bytes() -> [u8; 4096] {
    let mut data = [0; 4096]; data[0] = 0x0a; data[1] = 0x18; data[8] = 1; data
}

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
    if !words(STOCK, &mut out) || (protocol::BASELINE_EXTERNAL && protocol::sha256(STOCK) != protocol::ROM_HASH) {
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
    if stock.iter().any(|&w| w > 0x3fff) { return Err("STOP - stock backup contains non-14-bit data"); }
    if expected == &hash(stock) {
        if &out != stock { return Err("STOP - stock rollback target differs from backup"); }
        return Ok(out);
    }
    Ok(out)
}

pub fn writable(current: u16, expected: u16) -> bool {
    current <= 0x3fff && expected <= 0x3fff && current & expected == current
}

pub fn words_writable(current: &[u16], expected: &[u16]) -> bool {
    current.len() == expected.len() && current.iter().zip(expected).all(|(&a, &b)| writable(a, b))
}
