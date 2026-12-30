mod asm;
mod bench;
mod cpu;
mod diagnostic;
mod full;
mod link;
mod peripherals;
mod ui_time;
use cpu::Cpu;

use std::fs;
use std::io::{self, BufRead, Write};

fn words(path: &str) -> Result<Vec<u16>, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() > 4096 || bytes.len() % 2 != 0 {
        return Err("expected 1..2048 little-endian word slots".into());
    }
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let word = u16::from_le_bytes([b[0], b[1]]);
            if word > 0x3fff {
                Err(format!("word {i:04X} exceeds 14 bits"))
            } else {
                Ok(word)
            }
        })
        .collect()
}

fn trace_event(cpu: &mut Cpu, program: &[u16], action: &str) -> Result<u8, String> {
    if let Some(value) = action.strip_prefix("level:") {
        return cpu.observe(program, value.parse::<u8>().map_err(|e| e.to_string())?);
    }
    let input = match action {
        "reset" => 255,
        "fault" => 0xf0,
        "up" => 0,
        "down" => 1,
        _ => return Err(format!("unknown action: {action}")),
    };
    cpu.event(program, input)
}

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, remote, stock] if cmd == "pair-check" => {
            let source=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("gestures.asm");
            let draft=asm::assemble(&fs::read_to_string(source).map_err(|e| e.to_string())?)?;
            bench::pair(&words(remote)?, &words(stock)?,&draft)?;
        }
        [cmd, remote, stock, draft] if cmd == "pair-check" => {
            bench::pair(&words(remote)?, &words(stock)?,&words(draft)?)?;
        }
        [cmd, stock, draft] if cmd == "stock-check" => {
            bench::check(&words(stock)?, &words(draft)?)?;
        }
        [cmd, stock] if cmd == "linked-check" => {
            bench::linked(&words(stock)?)?;
        }
        [cmd, stock] if cmd == "timing-check" => {
            bench::characterize_timing(&words(stock)?)?;
        }
        [cmd] if cmd == "ui-time-check" => {
            ui_time::check()?;
        }
        [cmd, stock, draft] if cmd == "compare-presets" => {
            bench::compare_presets(&words(stock)?, &words(draft)?)?;
        }
        [cmd, src, dst] if cmd == "asm" => {
            let program = asm::assemble(&fs::read_to_string(src).map_err(|e| e.to_string())?)?;
            if !dst.ends_with(".w14") {
                return Err("use .w14 for an offline code fragment, not a device image".into());
            }
            let bytes: Vec<_> = program.iter().flat_map(|x| x.to_le_bytes()).collect();
            fs::File::create_new(dst).and_then(|mut f| f.write_all(&bytes)).map_err(|e| e.to_string())?;
            println!("{} words, {} bytes, offline fragment only", program.len(), bytes.len());
        }
        [cmd, stock, dst] if cmd == "link" => {
            if !dst.ends_with("-NON-FLASHABLE.bin") {
                return Err("linked output must end in -NON-FLASHABLE.bin; it is not flash-ready".into());
            }
            let (hook, ui) = link::sources()?;
            let linked = link::build(&words(stock)?, &hook, &ui)?;
            let bytes: Vec<_> = linked.iter().flat_map(|x| x.to_le_bytes()).collect();
            fs::File::create_new(dst).and_then(|mut f| f.write_all(&bytes)).map_err(|e| e.to_string())?;
            println!("{} words, {} bytes; linked target candidate, NON-FLASHABLE", linked.len(), bytes.len());
        }
        [cmd, stock, clock, dst] if cmd == "diagnostic" => {
            if !dst.ends_with("-NON-FLASHABLE.bin") {
                return Err("diagnostic output must end in -NON-FLASHABLE.bin; simulation only".into());
            }
            let clock = clock.parse::<u32>().map_err(|e| e.to_string())?;
            let image = diagnostic::build(&words(stock)?, clock)?;
            let bytes: Vec<_> = image.iter().flat_map(|x| x.to_le_bytes()).collect();
            fs::File::create_new(dst).and_then(|mut f| f.write_all(&bytes)).map_err(|e| e.to_string())?;
            println!("{} words, {} bytes; output-disabled diagnostic, SIMULATION ONLY", image.len(), bytes.len());
        }
        [cmd, stock, clock] if cmd == "diagnostic-check" => {
            bench::diagnostic(&words(stock)?, clock.parse::<u32>().map_err(|e| e.to_string())?)?;
        }
        [cmd, stock, clock, image] if cmd == "diagnostic-image-check" => {
            bench::diagnostic_image(&words(stock)?, clock.parse::<u32>().map_err(|e| e.to_string())?, &words(image)?)?;
        }
        [cmd, stock, image] if cmd == "diagnostic-static-check" => {
            diagnostic::validate_saved(&words(stock)?, &words(image)?)?;
            println!("Saved diagnostic passes static control-flow and no-output checks");
        }
        [cmd, stock, clock, dst] if cmd == "full" => {
            if !dst.ends_with("-NON-FLASHABLE.bin") {
                return Err("full output must end in -NON-FLASHABLE.bin; not approved for flashing".into());
            }
            let clock = clock.parse::<u32>().map_err(|e| e.to_string())?;
            let image = full::build(&words(stock)?, clock)?;
            let bytes: Vec<_> = image.iter().flat_map(|x| x.to_le_bytes()).collect();
            fs::File::create_new(dst).and_then(|mut f| f.write_all(&bytes)).map_err(|e| e.to_string())?;
            println!("{} words, {} bytes; full lamp candidate, NON-FLASHABLE", image.len(), bytes.len());
        }
        [cmd, stock, clock] if cmd == "full-check" => {
            bench::full(&words(stock)?, clock.parse::<u32>().map_err(|e| e.to_string())?)?;
        }
        [cmd, stock, clock, image] if cmd == "full-image-check" => {
            bench::full_image(&words(stock)?, clock.parse::<u32>().map_err(|e| e.to_string())?, &words(image)?)?;
        }
        [cmd, stock, clock] if cmd == "full-fault-check" => {
            bench::full_faults(&words(stock)?, clock.parse::<u32>().map_err(|e| e.to_string())?)?;
        }
        [cmd, stock, clock, image] if cmd == "full-fault-image-check" => {
            bench::full_fault_image(&words(stock)?, clock.parse::<u32>().map_err(|e| e.to_string())?, &words(image)?)?;
        }
        [cmd, stock, image] if cmd == "full-touch-image-check" => {
            bench::full_touch_latency_image(&words(stock)?, &words(image)?)?;
        }
        [cmd, stock, image] if cmd == "full-review-image-check" => {
            bench::full_review_image(&words(stock)?, &words(image)?)?;
        }
        [cmd, stock, image] if cmd == "radio-image-check" => {
            bench::radio_image(&words(stock)?, &words(image)?)?;
        }
        [cmd, remote, stock, image] if cmd == "radio-burst-image-check" => {
            bench::radio_burst_image(&words(remote)?, &words(stock)?, &words(image)?)?;
        }
        [cmd, path] if cmd == "inspect" => {
            let p = words(path)?;
            let branch = |i: usize| p.get(i).filter(|x| **x >> 11 == 3)
                .map(|x| format!("0x{:04X}", x & 2047)).unwrap_or_else(|| "not a GOTO".into());
            println!("{} words, {} nonzero; GOTO at 0: {}",p.len(),p.iter().filter(|&&x| x!=0).count(),branch(0));
            for (tag,name) in [(2,"CALL"),(3,"GOTO")] {
                let targets: Vec<_> = p.iter().filter(|x| **x >> 11 == tag).map(|x| (x & 2047) as usize).collect();
                println!("{name}: {} encodings; {} targets outside fragment; {} targeting zero words",
                    targets.len(), targets.iter().filter(|&&t| t>=p.len()).count(),
                    targets.iter().filter(|&&t| p.get(t)==Some(&0)).count());
            }
        }
        [cmd, path] if cmd == "check" => {
            let program = words(path)?;
            let mut cpu = Cpu::default();
            let mut count = 0;
            let mut init = false;
            for line in io::stdin().lock().lines() {
                let line = line.map_err(|e| e.to_string())?;
                let (action,expected)=line.split_once(' ').ok_or("expected ACTION LEVEL")?;
                let level=expected.parse::<u8>().map_err(|e| e.to_string())?;
                if action=="reset" {
                    cpu = Cpu::default();
                    init = true;
                }
                if !init { return Err("first event must be reset".into()); }
                let actual=trace_event(&mut cpu,&program,action)?;
                count+=1;
                if actual!=level {
                    return Err(format!("event {count} {action}: model={level}, target={actual}"));
                }
            }
            if count<2 {return Err("missing test events".into());}
            println!("{count} simulated event outputs match the host model");
        }
        _ => return Err("usage: mc003s-tools asm input.asm output.w14 | link receiver.bin output-NON-FLASHABLE.bin | diagnostic receiver.bin 4000000|8000000 output-NON-FLASHABLE.bin | full receiver.bin 8000000 output-NON-FLASHABLE.bin | full-check receiver.bin 8000000 | full-image-check receiver.bin 8000000 image.bin | full-fault-check receiver.bin 8000000 | full-fault-image-check receiver.bin 8000000 image.bin | full-touch-image-check receiver.bin image.bin | full-review-image-check receiver.bin image.bin | radio-image-check receiver.bin image.bin | radio-burst-image-check remote.bin receiver.bin image.bin | diagnostic-check receiver.bin 4000000|8000000 | diagnostic-image-check receiver.bin 4000000|8000000 image.bin | diagnostic-static-check receiver.bin image.bin | linked-check receiver.bin | timing-check receiver.bin | ui-time-check | inspect input | compare-presets receiver.bin gestures.w14 | stock-check receiver.bin gestures.w14 | pair-check remote.bin receiver.bin [gestures.w14] | check gestures.w14 < trace.txt".into())
    }
    Ok(())
}
