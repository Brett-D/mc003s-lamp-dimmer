use crate::protocol;

pub const STOCK: &[u8] = include_bytes!("synthetic-stock.bin");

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
        || stock[0x232] != 0x2a83 || stock[0x3d2] != 0x01bc
        || stock[0x3dd] != 0x217a || stock[0x3e2] != 0x133f || stock[0x605] != 0x290b
        || stock[0x4ec] != 0x03f4
        || stock[0x64e..].iter().any(|&v| v != 0) {
        return Err("STOP - stock receiver layout invalid");
    }
    if expected == &protocol::ROM_HASH {
        if &out != stock { return Err("STOP - stock rollback target differs from backup"); }
        return Ok(out);
    }
    let staged = out[0x4ec] != stock[0x4ec];
    if staged && (out[0x4ec] != 0x1ffc || out[0x605] != stock[0x605]
        || out[0x7fc..] != [0x0374, 0x21ef, 0x1ced, 0x1d00]) {
        return Err("STOP - selected indication hook/tail does not match reviewed layout");
    }
    for i in 0..0x64e {
        if matches!(i, 0x232 | 0x3d2 | 0x3dd | 0x3e2 | 0x605 | 0x4ec) {
            if staged && i == 0x4ec { continue; }
            if staged && i == 0x605 { continue; }
            if !staged && i == 0x4ec { continue; }
            let v = out[i];
            let upper = if staged { 0x749 } else { 0x738 };
            if v >> 11 != 3 || !(0x64e..upper).contains(&((v & 0x7ff) as usize)) {
                return Err("STOP - selected hook is outside reviewed ROM");
            }
        } else if out[i] != stock[i] {
            return Err("STOP - selected image changes stock ISR, dimmer or unreviewed ROM");
        }
    }
    if out[0x64e] == 0 || out[if staged { 0x749 } else { 0x738 }] == 0 {
        return Err("STOP - selected hook/UI is empty");
    }
    Ok(out)
}

pub fn writable(current: u16, expected: u16) -> bool {
    current <= 0x3fff && expected <= 0x3fff && current & expected == current
}

pub fn words_writable(current: &[u16], expected: &[u16]) -> bool {
    current.len() == expected.len() && current.iter().zip(expected).all(|(&a, &b)| writable(a, b))
}
