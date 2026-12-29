use mc003s_emulator::{decode, Cpu, Program};
use std::env;
use std::fs::File;
use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "Usage: mc003s-emulator demo [STEPS]
       mc003s-emulator run FILE [STEPS]
FILE: 4096 bytes, little-endian 14-bit words in 16-bit slots
STEPS: 1..=10000000 (default 100000)";

fn demo() -> Program {
    let mut p = [0; 2048];
    p[0] = 0x1806; // Jump over the interrupt vector.
    p[4..6].copy_from_slice(&[0x2c0c, 0x007e]); // Clear TMR0 flag and return.
    p[6..17].copy_from_slice(&[
        0x2a83, 0x3208, 0x0081, 0x2e83, // Internal clock, no prescaler.
        0x32fe, 0x0081, 0x3281, 0x008b, // Preload TMR0 and enable its interrupt.
        0, 0, 6, // Wait for overflow, then sleep after the handler.
    ]);
    p
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let file = match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("demo") => None,
        Some("run") => Some(args.next().ok_or(USAGE)?),
        Some("--help" | "-h") => {
            println!("{USAGE}");
            return Ok(());
        }
        _ => return Err(USAGE.into()),
    };
    let limit = match args.next() {
        None => 100_000,
        Some(s) => s
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|n| (1..=10_000_000).contains(n))
            .ok_or(USAGE)?,
    };
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let program = if let Some(path) = file {
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|f| f.take(4097).read_to_end(&mut bytes))
            .map_err(|_| "cannot read program file")?;
        decode(&bytes)?
    } else {
        demo()
    };
    let mut cpu = Cpu::default();
    let mut steps = 0;
    while steps < limit && !cpu.waiting() {
        cpu.step(&program)?;
        steps += 1;
    }
    let stop = if cpu.waiting() { "sleep" } else { "limit" };
    println!(
        "stop={stop} steps={steps} cycles={} interrupts={} peak_stack={} touch_scans={} eeprom_ops={} tx_frames={}",
        cpu.cycles, cpu.interrupts, cpu.peak_depth, cpu.board.scans,
        cpu.board.eeprom_ops.len(), cpu.board.tx_frames
    );
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
