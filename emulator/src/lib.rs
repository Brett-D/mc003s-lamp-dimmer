//! Offline MC003S instruction and peripheral model.

mod cpu;
mod peripherals;

pub use cpu::Cpu;
pub use peripherals::Board;

pub type Program = [u16; 2048];

/// Decode exactly one image, including any words not reached during execution.
pub fn decode(bytes: &[u8]) -> Result<Program, &'static str> {
    if bytes.len() != 4096 {
        return Err("expected exactly 4096 bytes");
    }
    let mut program = [0; 2048];
    for (word, &pair) in program.iter_mut().zip(bytes.as_chunks::<2>().0) {
        *word = u16::from_le_bytes(pair);
        if *word >= 0x4000 {
            return Err("expected 14-bit words in little-endian 16-bit slots");
        }
    }
    Ok(program)
}
