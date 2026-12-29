#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Idle, Status, Reset, Q, G, I, C, L, E, R, W, Stock, A, Addr, Word,
    EWrite, EErase, Preserve, StockPreserve, CErase, RErase, IWrite, CWrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    pub mode: Mode,
    pub address: u16,
    pub word: u16,
}

// Keep the rail driven between phases, but release it on every exit from a complete job.
pub struct ReleasePower(pub fn());

impl Drop for ReleasePower {
    fn drop(&mut self) { (self.0)(); }
}

pub fn decode(line: &[u8]) -> Result<Command, &'static str> {
    let mut fields = line.split(|&b| b == b' ');
    let mode = match fields.next().unwrap_or_default() {
        b"S" => Mode::Status, b"X" => Mode::Reset, b"Q" => Mode::Q, b"G" => Mode::G,
        b"I" => Mode::I, b"R" => Mode::R,
        b"C" | b"CONFIG-READ" => Mode::C,
        b"L" | b"INFO-READ" => Mode::L,
        b"E" | b"EEPROM-READ" => Mode::E,
        b"ADDR" => Mode::Addr, b"ROM-READ" => Mode::A,
        b"ARM-ROM-WORD" => Mode::Word, b"ARM-ROM-ERASE" => Mode::RErase,
        b"ARM-EEPROM-WRITE" => Mode::EWrite, b"ARM-EEPROM-ERASE" => Mode::EErase,
        b"ARM-CONFIG-ERASE" => Mode::CErase, b"ARM-CONFIG-WRITE" => Mode::CWrite,
        b"ARM-INFO-WRITE" => Mode::IWrite,
        _ => return Err("STOP - unknown command"),
    };
    let mut cmd = Command { mode, address: 0, word: 0 };
    if matches!(mode, Mode::A | Mode::Addr | Mode::Word) {
        cmd.address = fields.next().and_then(hex).filter(|&a| a <= 0x7ff)
            .ok_or("STOP - expected ROM address 0000..07FF")?;
    }
    if mode == Mode::Word {
        cmd.word = fields.next().and_then(hex).filter(|&w| w <= 0x3fff)
            .ok_or("STOP - expected ROM word 0000..3FFF")?;
    }
    if fields.next().is_some() { return Err("STOP - unexpected command arguments"); }
    Ok(cmd)
}

pub struct Decoder {
    line: [u8; 192],
    len: usize,
}

impl Decoder {
    pub fn new() -> Self { Self { line: [0; 192], len: 0 } }
    pub fn reset(&mut self) { self.len = 0; }

    pub fn feed(&mut self, byte: u8) -> Option<Result<&[u8], &'static str>> {
        if matches!(byte, b'\r' | b'\n') {
            let len = self.len;
            self.reset();
            return match len {
                0 => None,
                1..=192 => Some(Ok(&self.line[..len])),
                _ => Some(Err("STOP - command too long")),
            };
        }
        // Discard the entire overlong frame, never parse a suffix as a new command.
        if self.len <= self.line.len() {
            if self.len < self.line.len() { self.line[self.len] = byte; }
            self.len += 1;
        }
        None
    }
}

pub fn hex(b: &[u8]) -> Option<u16> {
    if b.is_empty() || b.len() > 4 { return None; }
    let mut value = 0u16;
    for &c in b {
        let n = match c { b'0'..=b'9' => c-b'0', b'a'..=b'f' => c-b'a'+10, b'A'..=b'F' => c-b'A'+10, _ => return None };
        value = value.checked_mul(16)?.checked_add(u16::from(n))?;
    }

    Some(value)
}

pub fn receiver_config_for_read(current: &[u16; 8], expected: &[u16; 8]) -> bool {
    if current == expected { return true; }
    let mut allowed = *expected;
    allowed[1] ^= 1;
    current == &allowed
}
