use crate::cpu::{Cpu, REQUEST, validate_layout};

const MAIN: usize = 0x3dd;
const LEVEL: usize = 0x40;
// Synthetic fixture only. Never replace with a captured pairing record.
const ID: [u8; 4] = [0x12, 0x34, 0x56, 0];

fn layout(stock: &[u16], draft: &[u16]) -> Result<(), String> {
    if stock.len() != 2048 || stock[0] != 0x180a || stock[10] != 0x1d92 || stock[9] != 0x1a96 {
        return Err("not the expected MC003S receiver layout".into());
    }
    let sites = validate_layout(stock, draft)?;
    println!(
        "RAM 61..6B: no stock direct references; {sites} indirect sites in image. Runtime guard enabled for receiver."
    );
    Ok(())
}

fn preload(level: u8) -> u16 {
    if level == 0 {
        0
    } else {
        u16::MAX - 383 * (100 - u16::from(level))
    }
}

fn output(c: &Cpu) -> u8 {
    if c.ram[0x26] | c.ram[0x27] == 0 {
        0
    } else {
        c.ram[LEVEL]
    }
}

fn reset_draft(model: &mut Cpu, draft: &[u16]) -> Result<(), String> {
    model.event(draft, 255)?;
    for _ in 0..3 {
        model.event(draft, 0)?;
    }
    Ok(())
}

fn draft_start(draft: &[u16]) -> Result<Cpu, String> {
    let mut model = Cpu::default();
    reset_draft(&mut model, draft)?;
    Ok(model)
}

fn check_recall(model: &mut Cpu, draft: &[u16], level: u8) -> Result<(), String> {
    if model.observe(draft, level)? != level {
        return Err("stock level not observed".into());
    }
    if level != 0 {
        for expected in [0, level] {
            for _ in 0..10 {
                model.event(draft, 1)?;
            }
            for _ in 0..33 {
                model.event(draft, 0)?;
            }
            if model.ram[REQUEST] != expected {
                return Err(format!(
                    "local tap expected {expected} after observing {level}"
                ));
            }
        }
    }
    Ok(())
}

fn verify_level(c: &Cpu, expected: u8, context: &str) -> Result<(), String> {
    let level = c.ram[LEVEL];
    let timer = u16::from_le_bytes([c.ram[0x26], c.ram[0x27]]);
    if level != expected || timer != preload(expected) {
        return Err(format!(
            "{context}: expected level {expected} and timer {:04X}, observed {level}/{timer:04X} at {:04X}",
            preload(expected),
            c.pc
        ));
    }
    Ok(())
}

pub fn compare_presets(stock: &[u16], draft: &[u16]) -> Result<(), String> {
    layout(stock, draft)?;
    for (path, entry) in [("remote", 0x1b3), ("local", 0x35c)] {
        for index in 0..4u8 {
            let mut original = Cpu::default();
            original.ram[0x3f] = index;
            original.ram[0x43] = 2;
            original.ram[0x40] = 0xff;
            original.ram[0x26..=0x27].fill(0xff);
            original.run(stock, entry)?;
            let next = (index + 1) % 4;
            let expected = [0u8, 40, 60, 90][usize::from(next)];
            let mut model = draft_start(draft)?;
            verify_level(&original, expected, path)?;
            check_recall(&mut model, draft, output(&original))?;
            if original.ram[0x3f] != next {
                return Err(format!("{path} index {index}: expected {next}"));
            }
            println!(
                "{path}: index {index} -> {next}, stock level {expected}, touch sync OK, stock timer {:04X}",
                preload(expected)
            );
        }
    }
    Ok(())
}

fn until(
    c: &mut Cpu,
    p: &[u16],
    budget: u64,
    condition: impl Fn(&Cpu) -> bool,
) -> Result<(), String> {
    let end = c.cycles + budget;
    while c.cycles < end {
        c.step(p).map_err(|e| format!("at {:04X}: {e}", c.pc))?;
        if condition(c) {
            return Ok(());
        }
    }
    Err(format!(
        "timeout PC {:04X}, IRQ {}, scans {}, packets {}, flags {:02X}/{:02X}, level {}",
        c.pc, c.interrupts, c.board.scans, c.board.packets, c.ram[11], c.ram[12], c.ram[LEVEL]
    ))
}

fn send(c: &mut Cpu, p: &[u16], sequence: u8, command: u8, bad_crc: bool) -> Result<(), String> {
    let before = c.board.packets;
    c.board.enqueue(
        &[0xdd, ID[0], ID[1], ID[2], ID[3], sequence, command, 0],
        bad_crc,
    )?;
    until(c, p, 100_000, |cpu| {
        cpu.pc == MAIN && cpu.board.radio[97] & 0x40 == 0
    })?;
    if c.board.packets != before + u64::from(!bad_crc) {
        return Err("unexpected radio FIFO read count".into());
    }
    Ok(())
}

fn packet(
    c: &mut Cpu,
    p: &[u16],
    sequence: u8,
    command: u8,
    bad_crc: bool,
    expected: u8,
) -> Result<(), String> {
    send(c, p, sequence, command, bad_crc)?;
    verify_level(c, expected, &format!("packet {sequence:02X}/{command:02X}"))?;
    println!("FIFO event {sequence:02X}/{command:02X}, CRC error {bad_crc}: level {expected}");
    Ok(())
}

fn dial_sweep(c: &mut Cpu, p: &[u16], draft: &[u16]) -> Result<(), String> {
    let mut model = draft_start(draft)?;
    let mut seq = 10;
    let up = (41..=90).chain([90]).map(|level| (0x44, level));
    let down = (10..=89).rev().map(|level| (0x45, level));
    for (command, level) in up.chain(down) {
        send(c, p, seq, command, false)?;
        seq += 1;
        verify_level(c, level, "dial")?;
        check_recall(&mut model, draft, output(c))?;
    }
    println!(
        "Stock dial: touch UI recalls every reported level from 40 up to 90 and back down to 10"
    );
    for (command, stored, timer) in [(0x45, 10, 0), (0x44, 11, preload(11))] {
        send(c, p, seq, command, false)?;
        check_recall(&mut model, draft, output(c))?;
        if c.ram[LEVEL] != stored || u16::from_le_bytes([c.ram[0x26], c.ram[0x27]]) != timer {
            return Err("unexpected low-end behavior in receiver".into());
        }
        println!(
            "Lower boundary {command:02X}: observed level {}, stock cursor {}",
            output(c),
            stored
        );
        seq += 1;
    }
    Ok(())
}

fn startup_checks(boot: &Cpu, p: &[u16], draft: &[u16]) -> Result<(), String> {
    let mut c = boot.clone();
    let mut model = draft_start(draft)?;
    let mut sequence = 0;
    for level in 1..=11 {
        sequence += 1;
        send(&mut c, p, sequence, 0x44, false)?;
        verify_level(&c, level, "dial after reset")?;
        check_recall(&mut model, draft, output(&c))?;
        if level <= 10 {
            for _ in 0..2 {
                sequence += 1;
                send(&mut c, p, sequence, 0x45, false)?;
                if output(&c) != 0 || c.ram[LEVEL] != level {
                    return Err("stock low-end mute mismatch".into());
                }
                check_recall(&mut model, draft, output(&c))?;
            }
        }
    }
    println!("Stock dial after reset: touch sync and recall checked from 1 through 11");
    let mut first = boot.clone();
    send(&mut first, p, 0, 0x49, false)?;
    verify_level(&first, 0, "stock sequence zero at startup")?;
    send(&mut first, p, 1, 0x49, false)?;
    verify_level(&first, 40, "stock next preset")?;
    println!("First sequence zero remains ignored by stock; UI does not process packets");
    Ok(())
}

fn scan(c: &mut Cpu, p: &[u16], value: u16, count: u64) -> Result<(), String> {
    let end = c.board.scans + count;
    c.board.touch_count = value;
    until(c, p, 100_000 * count, |x| {
        x.pc == MAIN && x.board.scans >= end
    })
}

fn linked_scan(c: &mut Cpu, p: &[u16], value: u16, count: u64, next_edge: &mut u64, interval: u64) -> Result<(), String> {
    let end = c.board.scans + count;
    let budget = c.cycles + 100_000 * count;
    c.board.touch_count = value;
    let mut context = None;
    while c.cycles < budget {
        if c.cycles >= *next_edge {
            *next_edge += interval;
            c.ram[12] |= 4;
        }
        if c.pc == 0x3e2 && p[0x3e2] >> 11 == 3 {
            let (w, status, depth) = c.context();
            context = Some((w, status & !0x40, depth));
        }
        c.step(p).map_err(|e| format!("at {:04X}: {e}", c.pc))?;
        if c.pc == 0x3e3 && context.is_some_and(|before| before != c.context()) {
            return Err("linked main hook violated stock W/STATUS/stack return contract".into());
        }
        if c.pc == MAIN && c.board.scans >= end {
            return Ok(());
        }
    }
    Err(format!("linked scan timeout at {:04X}, scans {}", c.pc, c.board.scans))
}

fn linked_send(c: &mut Cpu, p: &[u16], seq: u8, command: u8, next_edge: &mut u64, interval: u64) -> Result<(), String> {
    c.board.enqueue(&[0xdd, ID[0], ID[1], ID[2], ID[3], seq, command, 0], false)?;
    let budget = c.cycles + 100_000;
    while c.cycles < budget {
        if c.cycles >= *next_edge {
            *next_edge += interval;
            c.ram[12] |= 4;
        }
        c.step(p).map_err(|e| format!("at {:04X}: {e}", c.pc))?;
        if c.pc == MAIN && c.board.radio[97] & 0x40 == 0 {
            return Ok(());
        }
    }
    Err(format!("linked radio timeout at {:04X}", c.pc))
}

fn stack_probe(stock: &[u16], target: &[u16]) -> Result<(), String> {
    for (name, program, linked) in [("stock", stock, false), ("linked", target, true)] {
        let mut c = if linked { Cpu::linked() } else { Cpu::receiver() };
        c.board.eeprom[..4].copy_from_slice(&ID);
        until(&mut c, program, 1_000_000, |x| x.pc == MAIN)?;
        until(&mut c, program, 1_000_000, |x| x.pc == 0x14b)?;
        let depth = c.context().2;
        c.ram[12] |= 1;
        c.step(program)?;
        if c.pc != 4 || c.context().2 != depth + 1 {
            return Err(format!("{name}: ISR did not enter at stock touch helper 014B"));
        }
        println!("{name} at 014B: foreground depth {depth}, ISR depth {}; return PCs {:04X?}", c.context().2, c.peak_trace);
        if depth != 4 || c.context().2 != 5 {
            return Err(format!("{name}: expected stock 014B foreground depth 4 plus ISR"));
        }
        until(&mut c, program, 1_000_000, |x| x.pc == MAIN)?;
        let mut edge = c.cycles + 40_000;
        linked_scan(&mut c, program, 2048, 32, &mut edge, 40_000)?;
        for (seq, command) in [(1, 0x49), (2, 0x44), (3, 0x45), (4, 0x49)] {
            linked_send(&mut c, program, seq, command, &mut edge, 40_000)?;
            linked_scan(&mut c, program, 2048, 1, &mut edge, 40_000)?;
        }
        println!("{name} workload peak: {}/5 at {:04X}; return PCs {:04X?}", c.peak_depth, c.peak_site.unwrap_or_default(), c.peak_trace);
        if c.peak_depth != 5 || c.peak_site != Some(0x14b) {
            return Err(format!("{name} did not reproduce stock touch-helper ISR stack at 014B"));
        }
    }
    Ok(())
}

fn output_probe(stock: &[u16], target: &[u16]) -> Result<(), String> {
    for (name, program, linked) in [("stock", stock, false), ("linked", target, true)] {
        for (first, period) in [(100, 66_667), (66_667, 66_667), (100, 40_000)] {
            let mut c = if linked { Cpu::linked() } else { Cpu::receiver() };
            c.board.eeprom[..4].copy_from_slice(&ID);
            until(&mut c, program, 1_000_000, |x| x.pc == MAIN)?;
            let mut edge = c.cycles + first;
            linked_scan(&mut c, program, 2048, 3, &mut edge, period)?;
            linked_scan(&mut c, program, 1800, 12, &mut edge, period)?;
            linked_scan(&mut c, program, 2048, 40, &mut edge, period)?;
            verify_level(&c, 40, &format!("{name} tap at {period}"))?;
            if linked && c.ram[0x6f] & 1 != 0 {
                return Err(format!("linked startup edge at {first} latched a false fault"));
            }
            while c.cycles < edge {
                c.step(program)?;
            }
            c.ram[12] |= 4;
            edge += period;
            until(&mut c, program, 1_000, |x| x.pc == 0x2b9)?;
            while c.cycles < edge - 100 {
                c.step(program)?;
            }
            let before = c.board.rises;
            let mut edges = 0;
            while edges < 20 || c.cycles < edge - 100 {
                if c.cycles >= edge {
                    c.ram[12] |= 4;
                    edge += period;
                    edges += 1;
                }
                c.step(program)?;
            }
            let rises = c.board.rises - before;
            let expected = if period == 66_667 { 20 } else { 0 };
            if rises != expected || (linked && c.ram[0x6f] & 1 != 0) {
                return Err(format!("{name} output at {period}: {rises}/20 rises, expected {expected}; fault {}", c.ram[0x6f]));
            }
            println!("{name} output: first edge {first}, period {period}, {rises}/20 PA3 rises at level 40");
        }
    }
    Ok(())
}

fn startup_phases(stock: &[u16], target: &[u16]) -> Result<(), String> {
    for period in [66_667, 80_000] {
        for n in 0..32 {
            let first = period * (2 * n + 1) / 64;
            for (name, program, linked) in [("stock", stock, false), ("linked", target, true)] {
                let mut c = if linked { Cpu::linked() } else { Cpu::receiver() };
                c.board.eeprom[..4].copy_from_slice(&ID);
                until(&mut c, program, 1_000_000, |x| x.pc == MAIN)?;
                let mut edge = c.cycles + first;
                linked_scan(&mut c, program, 2048, 3, &mut edge, period)?;
                linked_scan(&mut c, program, 1800, 12, &mut edge, period)?;
                linked_scan(&mut c, program, 2048, 40, &mut edge, period)?;
                if c.ram[LEVEL] != 40 || (linked && c.ram[0x6f] & 1 != 0) {
                    return Err(format!("{name} phase {n}/32 at {period}: level {}, fault {}", c.ram[LEVEL], c.ram[0x6f]));
                }
            }
        }
        println!("Matched startup phases: stock and linked tap 40 at all 32 phases, period {period}");
    }
    Ok(())
}

pub fn characterize_timing(stock: &[u16]) -> Result<(), String> {
    let (hook, ui) = crate::link::sources()?;
    let target = crate::link::build(stock, &hook, &ui)?;
    let target = target.as_slice();
    println!("CHARACTERIZATION ONLY: known 8M UI timing failures; not acceptance");
    let boot = || -> Result<Cpu, String> {
        let mut c = Cpu::linked();
        c.board.eeprom[..4].copy_from_slice(&ID);
        until(&mut c, &target, 1_000_000, |x| x.pc == MAIN)?;
        Ok(c)
    };
    let mut c = boot()?;
    let mut edge = c.cycles + 80_000;
    linked_scan(&mut c, target, 2048, 3, &mut edge, 80_000)?;
    let start = c.cycles;
    for _ in 0..80 {
        linked_scan(&mut c, target, 1800, 1, &mut edge, 80_000)?;
        if c.ram[REQUEST] != 0 {
            break;
        }
    }
    let onset = c.cycles - start;
    if c.ram[REQUEST] != 10 || !(190_000..=220_000).contains(&(onset / 8)) {
        return Err(format!("8M hold onset unexpected: {} cycles, level {}", onset, c.ram[REQUEST]));
    }
    let previous = c.cycles;
    for _ in 0..10 {
        linked_scan(&mut c, target, 1800, 1, &mut edge, 80_000)?;
        if c.ram[REQUEST] != 10 {
            break;
        }
    }
    let step = c.cycles - previous;
    if c.ram[REQUEST] != 11 || !(14_000..=18_000).contains(&(step / 8)) {
        return Err(format!("8M hold step unexpected: {} cycles, level {}", step, c.ram[REQUEST]));
    }
    println!("8M fixture: hold onset {:.2} ms, step {:.2} ms", onset as f64 / 8_000.0, step as f64 / 8_000.0);

    let mut c = boot()?;
    let mut edge = c.cycles + 80_000;
    linked_scan(&mut c, target, 2048, 3, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 1800, 12, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 10, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 1800, 12, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 10, &mut edge, 80_000)?;
    if c.ram[REQUEST] != 40 || u16::from_le_bytes([c.ram[0x6a], c.ram[0x6b]]) == 0 {
        return Err("linked double tap did not enter preset mode".into());
    }
    let start = c.cycles;
    for _ in 0..320 {
        linked_scan(&mut c, target, 2048, 1, &mut edge, 80_000)?;
        if c.ram[0x6a] | c.ram[0x6b] == 0 {
            break;
        }
    }
    let timeout = c.cycles - start;
    if c.ram[0x6a] | c.ram[0x6b] != 0 || !(1_100_000..=1_300_000).contains(&(timeout / 8)) {
        return Err(format!("8M preset timeout unexpected: {} cycles", timeout));
    }
    println!("8M fixture: preset timeout {:.3} s", timeout as f64 / 8_000_000.0);

    let mut c = boot()?;
    let mut edge = c.cycles + 80_000;
    linked_scan(&mut c, target, 2048, 3, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 1800, 12, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 40, &mut edge, 80_000)?;
    verify_level(&c, 40, "8M fixture initial tap")?;
    linked_scan(&mut c, target, 1800, 20, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 38, &mut edge, 80_000)?;
    if c.ram[REQUEST] != 0 {
        return Err("8M spaced taps did not request off between contacts".into());
    }
    linked_scan(&mut c, target, 1800, 20, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 50, &mut edge, 80_000)?;
    if c.ram[REQUEST] != 40 || c.ram[0x6a] | c.ram[0x6b] != 0 {
        return Err(format!("8M spaced taps: request {}, preset {:02X}{:02X}, phase {}, pending {}", c.ram[REQUEST], c.ram[0x6b], c.ram[0x6a], c.ram[0x65], c.ram[0x69]));
    }
    println!("8M fixture: two 80 ms contacts 150 ms apart request off between taps; no preset mode");

    let mut c = boot()?;
    let mut edge = c.cycles + 80_000;
    linked_scan(&mut c, target, 2048, 3, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 1800, 12, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 40, &mut edge, 80_000)?;
    verify_level(&c, 40, "8M fixture initial tap")?;
    linked_scan(&mut c, target, 1800, 20, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 50, &mut edge, 80_000)?;
    if c.ram[REQUEST] != 0 || c.ram[0x26] | c.ram[0x27] != 0 {
        return Err("8M 200 ms gap did not blank output between contacts".into());
    }
    linked_scan(&mut c, target, 1800, 20, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 50, &mut edge, 80_000)?;
    if c.ram[REQUEST] != 40 || c.ram[0x6a] | c.ram[0x6b] != 0 {
        return Err("8M 200 ms gap unexpectedly entered preset mode".into());
    }
    println!("8M fixture: 200 ms gap requests off between contacts; no preset mode");

    let mut c = boot()?;
    let mut edge = c.cycles + 80_000;
    linked_scan(&mut c, target, 2048, 3, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 1800, 12, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 40, &mut edge, 80_000)?;
    verify_level(&c, 40, "8M fixture initial tap")?;
    linked_scan(&mut c, target, 1800, 63, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 10, &mut edge, 80_000)?;
    if !(44..=45).contains(&c.ram[REQUEST]) {
        return Err(format!("8M 250 ms contact unexpectedly requested {}", c.ram[REQUEST]));
    }
    println!("8M fixture: 250 ms contact raises 40 -> {} instead of toggling", c.ram[REQUEST]);

    let mut c = boot()?;
    let mut edge = c.cycles + 80_000;
    linked_scan(&mut c, target, 2048, 32, &mut edge, 80_000)?;
    for (seq, level) in [(1, 40), (2, 60), (3, 90)] {
        linked_send(&mut c, target, seq, 0x49, &mut edge, 80_000)?;
        linked_scan(&mut c, target, 2048, 1, &mut edge, 80_000)?;
        verify_level(&c, level, "8M stock remote preset")?;
    }
    if c.ram[REQUEST] != 90 {
        return Err(format!("8M remote 90 not observed: request {}, phase {}", c.ram[REQUEST], c.ram[0x65]));
    }
    linked_scan(&mut c, target, 1800, 15, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 50, &mut edge, 80_000)?;
    if c.ram[LEVEL] != 0 {
        return Err(format!("8M local off after remote 90: level {}, request {}, phase {}, samples {}, releases {}, pending {}, filter {:02X}", c.ram[LEVEL], c.ram[REQUEST], c.ram[0x65], c.ram[0x66], c.ram[0x67], c.ram[0x69], c.ram[0x3c]));
    }
    linked_send(&mut c, target, 4, 0x49, &mut edge, 80_000)?;
    linked_scan(&mut c, target, 2048, 1, &mut edge, 80_000)?;
    verify_level(&c, 0, "8M next stock remote preset")?;
    if c.ram[0x3f] != 0 {
        return Err("local off unexpectedly changed the stock remote preset index".into());
    }
    println!("Stock preset index preserved: remote 90 -> local off -> next remote preset remains off");
    Ok(())
}

pub fn linked(stock: &[u16]) -> Result<(), String> {
    let (hook, ui) = crate::link::sources()?;
    let target = crate::link::build(stock, &hook, &ui)?;
    stack_probe(stock, &target)?;
    output_probe(stock, &target)?;
    startup_phases(stock, &target)?;
    let mut c = Cpu::linked();
    c.board.eeprom[..4].copy_from_slice(&ID);
    until(&mut c, &target, 1_000_000, |x| x.pc == MAIN)?;
    if c.ram[0x63] != 40 || c.ram[0x6c] != 0 || c.ram[0x6d] != c.ram[0x39]
        || c.ram[0x6e] >= 32 || c.ram[0x6f] != 0 {
        return Err("linked reset did not initialize target UI and guards".into());
    }
    linked_rest(c, &target)
}

fn full_run(c: &mut Cpu, p: &[u16], ms: u64, clock: u32, raw: u16, edge: &mut Option<u64>, period: u64) -> Result<bool, String> {
    let end = c.cycles + ms * u64::from(clock / 1000);
    c.board.touch_count = raw;
    let mut dark = false;
    while c.cycles < end {
        if let Some(next) = *edge {
            if c.cycles >= next {
                c.ram[12] |= 4;
                *edge = Some(next + period);
            }
        }
        c.step(p).map_err(|e| format!("full at {:04X}: {e}", c.pc))?;
        dark |= c.ram[REQUEST] == 0;
    }
    Ok(dark)
}

fn full_tap(c: &mut Cpu, p: &[u16], clock: u32, edge: &mut Option<u64>, period: u64) -> Result<(), String> {
    full_run(c, p, 80, clock, 1800, edge, period)?;
    full_run(c, p, 400, clock, 2048, edge, period)?;
    Ok(())
}

fn remote_action(c: &mut Cpu, p: &[u16], seq: u8, command: u8, edge: &mut Option<u64>, period: u64) -> Result<(), String> {
    let mut next = edge.ok_or("remote action fixture requires sync")?;
    for _ in 0..10 {
        linked_send(c, p, seq, command, &mut next, period)?;
        *edge = Some(next);
        full_run(c, p, 10, 8_000_000, 2048, edge, period)?;
        next = edge.unwrap();
    }
    Ok(())
}

fn local_preset(c: &mut Cpu, p: &[u16], target: u8, edge: &mut Option<u64>, period: u64) -> Result<(), String> {
    let taps = match target {
        60 => 3,
        90 => 4,
        _ => return Err("invalid local preset fixture".into()),
    };
    for _ in 0..taps {
        full_run(c, p, 80, 8_000_000, 1800, edge, period)?;
        full_run(c, p, 120, 8_000_000, 2048, edge, period)?;
    }
    verify_level(c, target, "local preset fixture")
}

fn latency_run(c: &mut Cpu, p: &[u16], ms: u64, raw: u16, edge: &mut u64, period: u64) -> Result<Option<u64>, String> {
    c.board.touch_count = raw;
    let end = c.cycles + ms * 8000;
    let mut fault = None;
    while c.cycles < end {
        if c.cycles >= *edge {
            if c.ram[0x8e] & 64 != 0 {
                c.ram[12] |= 4;
            }
            *edge += period;
        }
        c.step(p).map_err(|e| format!("touch latency at {:04X}: {e}", c.pc))?;
        if c.ram[0x6f] & 8 != 0 && fault.is_none() {
            fault = Some(c.cycles);
        }
    }
    Ok(fault)
}

fn slow_timing(image: &[u16], latency: u32, period: u64) -> Result<(), String> {
    let mut c = Cpu::full();
    c.board.eeprom[..4].copy_from_slice(&ID);
    c.board.touch_latency = latency;
    until(&mut c, image, 1_000_000, |x| x.pc == MAIN)?;
    let mut edge = Some(c.cycles + 100);
    full_run(&mut c, image, 300, 8_000_000, 2048, &mut edge, period)?;
    full_tap(&mut c, image, 8_000_000, &mut edge, period)?;
    verify_level(&c, 40, "slow timing local fixture")?;
    let start = c.cycles;
    for _ in 0..700 {
        full_run(&mut c, image, 1, 8_000_000, 1800, &mut edge, period)?;
        if c.ram[REQUEST] != 40 {
            break;
        }
    }
    let onset = (c.cycles - start) / 8000;
    if c.ram[REQUEST] != 41 || !(480..=540).contains(&onset) {
        return Err(format!("slow hold at {latency}/{period}: {onset} ms, request {}", c.ram[REQUEST]));
    }
    let start = c.cycles;
    for _ in 0..90 {
        full_run(&mut c, image, 1, 8_000_000, 1800, &mut edge, period)?;
        if c.ram[REQUEST] != 41 {
            break;
        }
    }
    let step = (c.cycles - start) / 8000;
    if c.ram[REQUEST] != 42 || !(30..=50).contains(&step) {
        return Err(format!("slow ramp step at {latency}/{period}: {step} ms, request {}", c.ram[REQUEST]));
    }
    full_run(&mut c, image, 100, 8_000_000, 2048, &mut edge, period)?;
    full_run(&mut c, image, 80, 8_000_000, 1800, &mut edge, period)?;
    if full_run(&mut c, image, 200, 8_000_000, 2048, &mut edge, period)? {
        return Err(format!("slow double tap blanked at {latency}/{period}"));
    }
    full_run(&mut c, image, 80, 8_000_000, 1800, &mut edge, period)?;
    let mut preset_start = None;
    for _ in 0..500 {
        full_run(&mut c, image, 1, 8_000_000, 2048, &mut edge, period)?;
        if c.ram[0x6a] | c.ram[0x6b] != 0 {
            preset_start = Some(c.cycles);
            break;
        }
    }
    let start = preset_start.ok_or_else(|| format!("slow preset did not start at {latency}/{period}"))?;
    for _ in 0..3200 {
        full_run(&mut c, image, 1, 8_000_000, 2048, &mut edge, period)?;
        if c.ram[0x6a] | c.ram[0x6b] == 0 {
            break;
        }
    }
    let preset = (c.cycles - start) / 8000;
    if c.ram[0x6a] | c.ram[0x6b] != 0 || !(2900..=3100).contains(&preset) {
        return Err(format!("slow preset at {latency}/{period}: {preset} ms, timer {:02X}{:02X}", c.ram[0x6b], c.ram[0x6a]));
    }
    println!("Slow timing {latency}/{period}: hold {onset} ms, step {step} ms, preset {preset} ms; 200 ms double gap did not blank");
    Ok(())
}

fn slow_recovery(image: &[u16], latency: u32, period: u64) -> Result<(), String> {
    let mut c = Cpu::full();
    c.board.eeprom[..4].copy_from_slice(&ID);
    c.board.touch_latency = latency;
    until(&mut c, image, 1_000_000, |x| x.pc == MAIN)?;
    let mut edge = Some(c.cycles + 100);
    full_run(&mut c, image, 300, 8_000_000, 2048, &mut edge, period)?;
    local_preset(&mut c, image, 90, &mut edge, period)?;
    edge = None;
    full_run(&mut c, image, 250, 8_000_000, 2048, &mut edge, period)?;
    if c.ram[0x6f] & 9 != 1 || c.ram[REQUEST] != 0 || c.ram[LEVEL] != 0 || c.ram[5] & 8 != 0 {
        return Err(format!("slow missing sync at {latency}/{period}: flags {:02X}, request {}, level {}", c.ram[0x6f], c.ram[REQUEST], c.ram[LEVEL]));
    }
    for phase in 0..12 {
        let mut recovery = c.clone();
        let mut edge = Some(recovery.cycles + phase * 8000);
        let before = recovery.board.rises;
        full_run(&mut recovery, image, 300, 8_000_000, 2048, &mut edge, period)?;
        let rises = recovery.board.rises - before;
        if recovery.ram[0x6f] & 1 != 0 || recovery.ram[REQUEST] != 90 || recovery.ram[LEVEL] != 90 || rises == 0 {
            return Err(format!("slow recovery at {latency}/{period} phase {phase}: flags {:02X}, request {}, level {}, rises {rises}", recovery.ram[0x6f], recovery.ram[REQUEST], recovery.ram[LEVEL]));
        }
    }
    println!("Slow recovery {latency}/{period}: 12/12 phases restore 90 by 300 ms");
    Ok(())
}

pub fn full_touch_latency_image(stock: &[u16], image: &[u16]) -> Result<(), String> {
    if image != crate::full::build(stock, 8_000_000)?.as_slice() {
        return Err("saved touch latency candidate does not match its stock/8M build".into());
    }
    let mut cases = Vec::new();
    for latency in [12, 4096, 6000, 8192, 12000, 20000, 32000] {
        for period in [66_667, 80_000] {
            cases.push((latency, period, false, false));
        }
    }
    for period in [66_667, 80_000] {
        cases.push((8192, period, true, false));
        for latency in [6000, 8192] {
            cases.push((latency, period, false, true));
        }
    }
    for (latency, period, linked, stall) in cases {
        let mut c = Cpu::full();
        c.board.eeprom[..4].copy_from_slice(&ID);
        c.board.touch_latency = latency;
        c.ram[0x94] = 0x80;
        let mut edge = period / 8;
        until(&mut c, image, 1_000_000, |x| x.pc == MAIN)?;
        if c.ram[0x2a] | c.ram[0x2b] != 0 {
            return Err(format!("stock reset did not initialize both timeout counters: {:02X}{:02X}", c.ram[0x2b], c.ram[0x2a]));
        }
        let mut fault = None;
        let contact_ms = if latency > 12000 { 200 } else { 100 };
        for (ms, raw) in [(1000, 2048), (contact_ms, 1818), (600, 2048), (450, 2048)] {
            if linked {
                c.board.touch_latency = u32::from(raw) * 4 + 512;
            }
            let before = c.board.rises;
            let scans = c.board.scans;
            let start = c.cycles;
            if ms == 450 {
                c.board.stalled_touch = stall;
                c.board.enqueue(&[0xdd, ID[0], ID[1], ID[2], ID[3], 1, 0x44, 0], false)?;
            }
            fault = fault.or(latency_run(&mut c, image, ms, raw, &mut edge, period)?);
            if ms == 1000 {
                if c.ram[0x6f] & 9 != 0 || c.ram[REQUEST] != 0 || c.ram[LEVEL] != 0 || c.board.rises != before || c.board.scans < 100 {
                    return Err(format!("latency {latency}, linked {linked}, period {period}: startup fault/idle output, flags {:02X}, request {}, level {}, rises {}, scans {}", c.ram[0x6f], c.ram[REQUEST], c.ram[LEVEL], c.board.rises - before, c.board.scans));
                }
            } else if ms == 600 {
                if c.ram[0x6f] & 9 != 0 || c.ram[REQUEST] != 40 || c.ram[LEVEL] != 40 || c.board.rises == before || c.board.scans <= scans {
                    return Err(format!("latency {latency}, linked {linked}, period {period}: local touch failed, flags {:02X}, request {}, level {}, rises {}, scans {}", c.ram[0x6f], c.ram[REQUEST], c.ram[LEVEL], c.board.rises - before, c.board.scans - scans));
                }
            } else if ms == 450 {
                if c.board.packets != 1 || c.ram[0x39] != 1 {
                    return Err(format!("latency {latency}, linked {linked}, period {period}, stall {stall}: remote packet not accepted, packets {}, sequence {}", c.board.packets, c.ram[0x39]));
                }
                if stall {
                    let at = fault.ok_or("true touch stall did not latch sensor fault")?;
                    if c.ram[0x6f] & 9 != 9 || c.ram[REQUEST] != 0 || c.ram[LEVEL] != 0 || c.ram[5] & 8 != 0
                        || c.board.scans != scans || !(10..=25).contains(&((at - start) / 8000)) {
                        return Err(format!("latency {latency}, period {period}: true stall not isolated, flags {:02X}, request {}, level {}, PA3 {}, scans {}, fault {} ms", c.ram[0x6f], c.ram[REQUEST], c.ram[LEVEL], c.ram[5] & 8 != 0, c.board.scans - scans, (at - start) / 8000));
                    }
                } else if fault.is_some() || c.ram[0x6f] & 9 != 0 || c.ram[REQUEST] != 41 || c.ram[LEVEL] != 41 || c.board.rises == before || c.board.scans <= scans {
                    return Err(format!("latency {latency}, linked {linked}, period {period}: remote failed/false stall, flags {:02X}, request {}, level {}, rises {}, scans {}, fault {fault:?}", c.ram[0x6f], c.ram[REQUEST], c.ram[LEVEL], c.board.rises - before, c.board.scans - scans));
                }
            }
        }
        println!("Touch conversion latency {latency} cycles (linked={linked}, stall={stall}), period {period}: local/remote and sensor fault behavior match");
    }
    for latency in [6000, 8192] {
        for period in [66_667, 80_000] {
            slow_timing(image, latency, period)?;
            slow_recovery(image, latency, period)?;
        }
    }
    Ok(())
}

fn review_run(c: &mut Cpu, p: &[u16], ms: u64, raw: u16, edge: &mut Option<u64>, period: u64) -> Result<(u64, u64, u64, bool), String> {
    let end = c.cycles + ms * 8000;
    let mut streak = 0;
    let mut longest = 0;
    let mut after_fault = 0;
    let mut rises_after_fault = 0;
    let mut fault = false;
    c.board.touch_count = raw;
    while c.cycles < end {
        if let Some(next) = *edge {
            if c.cycles >= next {
                c.ram[12] |= 4;
                *edge = Some(next + period);
            }
        }
        let before = c.cycles;
        let previous_high = c.ram[5] & 8 != 0;
        let previous_fault = c.ram[0x6f] & 8 != 0;
        let rises = c.board.rises;
        c.step(p).map_err(|e| format!("touch review at {:04X}: {e}", c.pc))?;
        if previous_fault || c.ram[0x6f] & 8 != 0 {
            fault = true;
            if previous_high {
                after_fault += c.cycles - before;
            }
            rises_after_fault += c.board.rises - rises;
        }
        streak = if previous_high { streak + c.cycles - before } else { 0 };
        longest = longest.max(streak);
    }
    Ok((longest, after_fault, rises_after_fault, fault))
}

pub fn full_review_image(stock: &[u16], image: &[u16]) -> Result<(), String> {
    if image != crate::full::build(stock, 8_000_000)?.as_slice() {
        return Err("saved touch review candidate does not match its stock/8M build".into());
    }
    for (period, latency) in [(66_667, 6000), (80_000, 8192)] {
        let boot = |linked| -> Result<Cpu, String> {
            let mut c = if linked { Cpu::full() } else { Cpu::receiver() };
            c.board.eeprom[..4].copy_from_slice(&ID);
            c.board.touch_latency = latency;
            c.ram[0x94] = 0x80;
            let p = if linked { image } else { stock };
            until(&mut c, p, 1_000_000, |x| x.pc == MAIN)?;
            let mut edge = Some(c.cycles + 100);
            full_run(&mut c, p, 500, 8_000_000, 2048, &mut edge, period)?;
            Ok(c)
        };
        let idle = boot(true)?;
        let mut ordinary = idle.clone();
        let mut edge = Some(ordinary.cycles + 100);
        full_run(&mut ordinary, image, 90, 8_000_000, 1818, &mut edge, period)?;
        full_run(&mut ordinary, image, 1100, 8_000_000, 2048, &mut edge, period)?;
        verify_level(&ordinary, 40, "ordinary 90 ms local tap")?;
        if ordinary.ram[REQUEST] != 40 || ordinary.board.rises == 0 {
            return Err(format!("ordinary tap at {period}: request {}, rises {}", ordinary.ram[REQUEST], ordinary.board.rises));
        }
        for delta in [0, 8, 10, 11, 12, 16, 20, 24, 32] {
            let mut c = idle.clone();
            let mut edge = Some(c.cycles + 100);
            full_run(&mut c, image, 1200, 8_000_000, 2048 - delta, &mut edge, period)?;
            if c.ram[0x6f] & 0x0b != 0 || c.ram[REQUEST] != 0 || c.ram[LEVEL] != 0 || c.ram[0x26] | c.ram[0x27] != 0 {
                return Err(format!("idle drift {delta} at {period}: flags {:02X}, request {}, level {}, timer {:02X}{:02X}", c.ram[0x6f], c.ram[REQUEST], c.ram[LEVEL], c.ram[0x27], c.ram[0x26]));
            }
        }
        for (step, dwell) in [(5, 12), (8, 20), (10, 20), (12, 20), (20, 20), (230, 100)] {
            for linked in [false, true] {
                let mut c = boot(linked)?;
                let p = if linked { image } else { stock };
                let mut edge = Some(c.cycles + 100);
                let mut value = 2048u16;
                while value > 1818 {
                    value = value.saturating_sub(step).max(1818);
                    full_run(&mut c, p, dwell, 8_000_000, value, &mut edge, period)?;
                }
                full_run(&mut c, p, 120, 8_000_000, 1818, &mut edge, period)?;
                let before = c.board.rises;
                full_run(&mut c, p, 550, 8_000_000, 2048, &mut edge, period)?;
                if c.ram[LEVEL] != 40 || c.board.rises == before || (linked && c.ram[REQUEST] != 40) {
                    return Err(format!("approach {step}/{dwell} linked={linked} at {period}: flags {:02X}, request {}, level {}, rises {}", c.ram[0x6f], c.ram[REQUEST], c.ram[LEVEL], c.board.rises - before));
                }
            }
        }
        for raw in [0x0fff, 0x1000, 0x1001, 0x1200, 0x1800, 0x2000, 0x2800, 0x4000, 0x8000] {
            let mut c = Cpu::full();
            c.board.eeprom[..4].copy_from_slice(&ID);
            c.board.touch_latency = latency;
            c.ram[0x94] = 0x80;
            let mut edge = Some(period / 8);
            full_run(&mut c, image, 520, 8_000_000, raw, &mut edge, period)?;
            if c.ram[0x6f] & 0x0b != 0 || c.ram[REQUEST] != 0 || c.ram[LEVEL] != 0 || c.board.rises != 0 {
                return Err(format!("raw {raw:04X} at {period}: flags {:02X}, request {}, level {}, rises {}", c.ram[0x6f], c.ram[REQUEST], c.ram[LEVEL], c.board.rises));
            }
        }
        let mut lit = idle.clone();
        let mut edge = Some(lit.cycles + 100);
        full_run(&mut lit, image, 90, 8_000_000, 1818, &mut edge, period)?;
        full_run(&mut lit, image, 550, 8_000_000, 2048, &mut edge, period)?;
        verify_level(&lit, 40, "touch review lit fixture")?;
        let mut remote_lit = idle.clone();
        let mut edge = Some(remote_lit.cycles + 100);
        remote_action(&mut remote_lit, image, 1, 0x49, &mut edge, period)?;
        verify_level(&remote_lit, 40, "touch review remote-lit fixture")?;
        let before = remote_lit.board.rises;
        full_run(&mut remote_lit, image, 150, 8_000_000, 2048, &mut edge, period)?;
        if remote_lit.board.rises - before < 14 || remote_lit.ram[REQUEST] != 40 {
            return Err(format!("remote-lit control at {period} did not sustain output"));
        }
        for (lit_state, base) in [(false, &idle), (true, &lit)] {
            let mut stock_rises = None;
            for linked in [false, true] {
                let mut c = if linked { base.clone() } else { boot(false)? };
                if lit_state && !linked {
                    let mut edge = Some(c.cycles + 100);
                    full_run(&mut c, stock, 90, 8_000_000, 1818, &mut edge, period)?;
                    full_run(&mut c, stock, 550, 8_000_000, 2048, &mut edge, period)?;
                }
                let p = if linked { image } else { stock };
                let mut edge = Some(c.cycles + 100);
                for _ in 0..10 {
                    if c.board.radio[97] & 64 == 0 {
                        c.board.enqueue(&[0xee, ID[0], ID[1], ID[2], ID[3], 1, 0, 0], false)?;
                    }
                    full_run(&mut c, p, 10, 8_000_000, 2048, &mut edge, period)?;
                    if c.seen[0x4ea] {
                        break;
                    }
                }
                if !c.seen[0x4ea] {
                    return Err(format!("pair hold did not enter 04EA linked={linked} lit={lit_state}"));
                }
                full_run(&mut c, p, 900, 8_000_000, 2048, &mut edge, period)?;
                let before = c.board.rises;
                full_run(&mut c, p, 200, 8_000_000, 2048, &mut edge, period)?;
                let rises = c.board.rises - before;
                if !lit_state && (c.ram[LEVEL] != 35 || c.ram[0x26] | c.ram[0x27] != 0 || rises != 0 || (linked && c.ram[REQUEST] != 0)) {
                    return Err(format!("dark pair hold linked={linked}: request {}, level {}, timer {:02X}{:02X}, late rises {}", c.ram[REQUEST], c.ram[LEVEL], c.ram[0x27], c.ram[0x26], rises));
                }
                if lit_state {
                    if let Some(expected) = stock_rises {
                        if rises.abs_diff(expected) > 3 {
                            return Err(format!("lit pair hold: stock {expected}, candidate {rises} late rises"));
                        }
                    } else {
                        stock_rises = Some(rises);
                    }
                }
            }
        }
        let mut max_high = 0;
        for delay in [0, 10, 30, 50, 80, 120] {
            for phase in [0, 3, 6, 9] {
                let mut c = remote_lit.clone();
                let mut edge = edge;
                full_run(&mut c, image, phase, 8_000_000, 2048, &mut edge, period)?;
                c.board.stalled_touch = true;
                let (_, lead_high, lead_rises, prior) = review_run(&mut c, image, delay, 2048, &mut edge, period)?;
                edge = None;
                let (high, after, rises, fault) = review_run(&mut c, image, 180, 2048, &mut edge, period)?;
                max_high = max_high.max(high);
                if high > 25 * 8000 || lead_high + after > 160 || lead_rises + rises != 0 || (delay >= 30 && !prior) {
                    return Err(format!("stall/sync {delay}/{phase} at {period}: longest high {high} cycles, post-fault high {lead_high}+{after}, rises {lead_rises}+{rises}, prior latch {prior}"));
                }
                if c.ram[0x6f] & 9 != 9 || c.ram[REQUEST] != 0 || c.ram[LEVEL] != 0 || c.ram[5] & 8 != 0 || c.ram[0x26] | c.ram[0x27] != 0 {
                    return Err(format!("stall/sync overlap {delay}/{phase} at {period}: flags {:02X}, request {}, level {}, PA3 {}, timer {:02X}{:02X}", c.ram[0x6f], c.ram[REQUEST], c.ram[LEVEL], c.ram[5] & 8 != 0, c.ram[0x27], c.ram[0x26]));
                }
                if prior && (high != 0 || after != 0 || rises != 0) {
                    return Err(format!("new PA3 activity after sensor fault {delay}/{phase} at {period}: high {high}, after {after}, rises {rises}"));
                }
                if !fault {
                    return Err(format!("sensor latch absent at {delay}/{phase} at {period}"));
                }
            }
        }
        println!("Review {period}: 24 remote-lit stall/sync overlaps, longest high {:.3} ms, no post-fault rises", max_high as f64 / 8000.);
        for delta in [0, 8, 9, 10, 11, 16, 24, 32, 48] {
            let mut c = idle.clone();
            let mut edge = Some(c.cycles + 100);
            full_run(&mut c, image, 90, 8_000_000, 1818, &mut edge, period)?;
            for ms in [1100, 1800] {
                let before = c.board.rises;
                full_run(&mut c, image, ms, 8_000_000, 2048 - delta, &mut edge, period)?;
                if c.ram[0x6f] & 0x0b != 0 || c.ram[REQUEST] != 40 || c.board.rises == before {
                    return Err(format!("release drift {delta} at {period}: flags {:02X}, request {}, rises {}", c.ram[0x6f], c.ram[REQUEST], c.board.rises - before));
                }
                verify_level(&c, 40, "release with drift")?;
            }
        }
        println!("Touch review {period}: idle/release drift, gradual approach, 16-bit raw and dark/lit pairing pass");
    }
    Ok(())
}

pub fn full(stock: &[u16], clock: u32) -> Result<(), String> {
    let image = crate::full::build(stock, clock)?;
    full_image(stock, clock, &image)
}

pub fn full_image(stock: &[u16], clock: u32, image: &[u16]) -> Result<(), String> {
    if image != crate::full::build(stock, clock)?.as_slice() {
        return Err("saved full candidate does not match its stock/8M build".into());
    }
    if image[0x004..=0x009] != stock[0x004..=0x009]
        || image[0x296..=0x2ef] != stock[0x296..=0x2ef]
        || image[0x194..=0x1d2] != stock[0x194..=0x1d2] {
        return Err("full candidate changed factory ISR or dimming bytes".into());
    }
    let mut c = Cpu::full();
    c.board.eeprom[..4].copy_from_slice(&ID);
    let eeprom = c.board.eeprom;
    until(&mut c, &image, 1_000_000, |x| x.pc == MAIN)?;
    let period = if clock == 8_000_000 { 80_000 } else { 40_000 };
    let mut edge = Some(c.cycles + 100);
    full_run(&mut c, &image, 300, clock, 2048, &mut edge, period)?;
    full_tap(&mut c, &image, clock, &mut edge, period)?;
    if c.ram[LEVEL] != 40 || u16::from_le_bytes([c.ram[0x26], c.ram[0x27]]) != preload(40) {
        return Err(format!("full tap: level {}, request {}, event {:02X}, phase {}, samples {}, filter {:02X}, flags {:02X}, raw {:02X}{:02X}, baseline {:02X}{:02X}, elapsed {:02X}{:02X}, last {:02X}, scans {}, PC {:04X}",
            c.ram[LEVEL], c.ram[REQUEST], c.ram[0x61], c.ram[0x65], c.ram[0x66], c.ram[0x3c], c.ram[0x6f], c.ram[0x5d], c.ram[0x5c], c.ram[0x41], c.ram[0x7f], c.ram[0x6d], c.ram[0x6c], c.ram[0x6e], c.board.scans, c.pc));
    }
    full_run(&mut c, &image, 250, clock, 1800, &mut edge, period)?;
    full_run(&mut c, &image, 400, clock, 2048, &mut edge, period)?;
    if c.ram[LEVEL] != 0 || c.ram[REQUEST] != 0 {
        return Err(format!("full 250 ms toggle: level {}, request {}, event {:02X}, phase {}, samples {}, filter {:02X}, flags {:02X}, elapsed {:02X}{:02X}, scans {}",
            c.ram[LEVEL], c.ram[REQUEST], c.ram[0x61], c.ram[0x65], c.ram[0x66], c.ram[0x3c], c.ram[0x6f], c.ram[0x6d], c.ram[0x6c], c.board.scans));
    }
    if c.ram[5] & 8 != 0 {
        return Err("full off left PA3 high".into());
    }
    full_tap(&mut c, &image, clock, &mut edge, period)?;
    if c.ram[LEVEL] != 40 || c.ram[REQUEST] != 40 {
        return Err(format!("full recall: level {}, request {}, event {:02X}, phase {}, samples {}, flags {:02X}, filter {:02X}, elapsed {:02X}{:02X}",
            c.ram[LEVEL], c.ram[REQUEST], c.ram[0x61], c.ram[0x65], c.ram[0x66], c.ram[0x6f], c.ram[0x3c], c.ram[0x6d], c.ram[0x6c]));
    }
    full_run(&mut c, &image, 80, clock, 1800, &mut edge, period)?;
    if full_run(&mut c, &image, 200, clock, 2048, &mut edge, period)? {
        return Err("full 200 ms double-tap gap requested off".into());
    }
    verify_level(&c, 40, "full 200 ms gap")?;
    if full_run(&mut c, &image, 80, clock, 1800, &mut edge, period)? {
        return Err("full second contact requested off".into());
    }
    full_run(&mut c, &image, 400, clock, 2048, &mut edge, period)?;
    if c.ram[REQUEST] != 40 || c.ram[0x6a] | c.ram[0x6b] == 0 {
        return Err("full 200 ms double tap did not enter presets".into());
    }
    full_run(&mut c, &image, 3_100, clock, 2048, &mut edge, period)?;
    if c.ram[0x6a] | c.ram[0x6b] != 0 {
        return Err(format!("full preset did not expire by 3.1 s: timer {:02X}{:02X}, elapsed {:02X}{:02X}, event {:02X}, seq {:02X}/{:02X}, phase {}, pending {}, last {}", c.ram[0x6b], c.ram[0x6a], c.ram[0x6d], c.ram[0x6c], c.ram[0x61], c.ram[0x39], c.ram[0x4f], c.ram[0x65], c.ram[0x69], c.ram[0x6e]));
    }
    full_run(&mut c, &image, 499, clock, 1800, &mut edge, period)?;
    if c.ram[REQUEST] != 40 {
        return Err(format!("full hold ramped before 499 ms: {}", c.ram[REQUEST]));
    }
    full_run(&mut c, &image, 51, clock, 1800, &mut edge, period)?;
    if !(41..=42).contains(&c.ram[REQUEST]) {
        return Err(format!("full hold onset outside 500 ms band: request {}, event {:02X}, phase {}, samples {}, filter {:02X}, flags {:02X}, elapsed {:02X}{:02X}, last {:02X}",
            c.ram[REQUEST], c.ram[0x61], c.ram[0x65], c.ram[0x66], c.ram[0x3c], c.ram[0x6f], c.ram[0x6d], c.ram[0x6c], c.ram[0x6e]));
    }
    let onset = c.ram[REQUEST];
    full_run(&mut c, &image, 40, clock, 1800, &mut edge, period)?;
    if c.ram[REQUEST] != onset + 1 {
        return Err(format!("full 40 ms step failed: {}", c.ram[REQUEST]));
    }
    full_run(&mut c, &image, 200, clock, 2048, &mut edge, period)?;
    let before = c.ram[REQUEST];
    full_run(&mut c, &image, 600, clock, 1800, &mut edge, period)?;
    if c.ram[REQUEST] >= before {
        return Err(format!("full release did not reverse: before {before}, request {}, phase {}, flags {:02X}, filter {:02X}", c.ram[REQUEST], c.ram[0x65], c.ram[0x68], c.ram[0x3c]));
    }
    full_run(&mut c, &image, 100, clock, 2048, &mut edge, period)?;
    let remembered = c.ram[REQUEST];
    let mut next = edge.unwrap_or(c.cycles);
    linked_send(&mut c, &image, 1, 0x49, &mut next, period)?;
    edge = Some(next);
    full_run(&mut c, &image, 30, clock, 2048, &mut edge, period)?;
    verify_level(&c, 0, "remote off after local ramp")?;
    full_run(&mut c, &image, 80, clock, 1800, &mut edge, period)?;
    full_run(&mut c, &image, 50, clock, 2048, &mut edge, period)?;
    let mut next = edge.unwrap_or(c.cycles);
    linked_send(&mut c, &image, 2, 0x49, &mut next, period)?;
    edge = Some(next);
    full_run(&mut c, &image, 400, clock, 2048, &mut edge, period)?;
    if c.ram[REQUEST] != remembered || c.ram[LEVEL] != remembered {
        return Err(format!("expected remote recall {remembered}, request {}, level {}", c.ram[REQUEST], c.ram[LEVEL]));
    }
    let mut same = Cpu::full();
    same.board.eeprom[..4].copy_from_slice(&ID);
    until(&mut same, &image, 1_000_000, |x| x.pc == MAIN)?;
    let mut same_edge = Some(same.cycles + 100);
    full_run(&mut same, &image, 300, clock, 2048, &mut same_edge, period)?;
    full_tap(&mut same, &image, clock, &mut same_edge, period)?;
    verify_level(&same, 40, "pending local tap fixture")?;
    full_run(&mut same, &image, 80, clock, 1800, &mut same_edge, period)?;
    full_run(&mut same, &image, 50, clock, 2048, &mut same_edge, period)?;
    let mut next = same_edge.unwrap_or(same.cycles);
    linked_send(&mut same, &image, 1, 0x49, &mut next, period)?;
    same_edge = Some(next);
    full_run(&mut same, &image, 400, clock, 2048, &mut same_edge, period)?;
    if same.ram[REQUEST] != 0 || same.ram[LEVEL] != 0 {
        return Err("remote toggle failed to cancel pending local tap".into());
    }
    let mut ramp = Cpu::full();
    ramp.board.eeprom[..4].copy_from_slice(&ID);
    until(&mut ramp, &image, 1_000_000, |x| x.pc == MAIN)?;
    let mut ramp_edge = Some(ramp.cycles + 100);
    full_run(&mut ramp, &image, 300, clock, 2048, &mut ramp_edge, period)?;
    local_preset(&mut ramp, image, 60, &mut ramp_edge, period)?;
    full_run(&mut ramp, &image, 3_000, clock, 1800, &mut ramp_edge, period)?;
    verify_level(&ramp, 90, "same-level remote ramp limit")?;
    if ramp.ram[0x65] != 3 {
        return Err("same-level remote fixture did not enter ramp".into());
    }
    for _ in 0..10 {
        let mut next = ramp_edge.unwrap_or(ramp.cycles);
        linked_send(&mut ramp, &image, 3, 0x44, &mut next, period)?;
        ramp_edge = Some(next);
        full_run(&mut ramp, &image, 10, clock, 1800, &mut ramp_edge, period)?;
    }
    full_run(&mut ramp, &image, 30, clock, 1800, &mut ramp_edge, period)?;
    if ramp.ram[0x65] != 0 || ramp.ram[REQUEST] != 90 {
        return Err(format!("same-level remote action failed to cancel active ramp: phase {}, request {}, level {}, seq {:02X}/{:02X}, flags {:02X}, timer {:02X}{:02X}",
            ramp.ram[0x65], ramp.ram[REQUEST], ramp.ram[LEVEL], ramp.ram[0x39], ramp.ram[0x4f], ramp.ram[0x6f], ramp.ram[0x27], ramp.ram[0x26]));
    }
    let mut stall = Cpu::full();
    stall.board.eeprom[..4].copy_from_slice(&ID);
    until(&mut stall, &image, 1_000_000, |x| x.pc == MAIN)?;
    let mut stall_edge = Some(stall.cycles + 100);
    full_run(&mut stall, &image, 300, clock, 2048, &mut stall_edge, period)?;
    full_tap(&mut stall, &image, clock, &mut stall_edge, period)?;
    verify_level(&stall, 40, "full stall fixture")?;
    stall.board.stalled_touch = true;
    full_run(&mut stall, &image, 250, clock, 1800, &mut stall_edge, period)?;
    if stall.ram[0x6f] & 1 == 0 || stall.ram[REQUEST] != 0 || stall.ram[0x26] | stall.ram[0x27] != 0 || stall.ram[5] & 8 != 0 {
        return Err(format!("full touch stall did not latch off: flags {:02X}, request {}, timer {:02X}{:02X}, PA3 {}, counter {:02X}{:02X}, scans {}, PC {:04X}",
            stall.ram[0x6f], stall.ram[REQUEST], stall.ram[0x27], stall.ram[0x26], stall.ram[5] & 8 != 0, stall.ram[0x2b], stall.ram[0x2a], stall.board.scans, stall.pc));
    }
    stall.board.stalled_touch = false;
    full_run(&mut stall, &image, 200, clock, 2048, &mut stall_edge, period)?;
    if stall.ram[REQUEST] != 0 || stall.ram[5] & 8 != 0 {
        return Err("full touch stall recovered without reset".into());
    }
    println!("Full {clock}: remote cancels pending/ramp; release reverses; touch stall latches off; peak stack {}/5", c.peak_depth);
    if c.board.eeprom != eeprom {
        return Err("full candidate changed synthetic EEPROM".into());
    }
    if c.peak_depth > 5 {
        return Err(format!("full stack exceeded 5: {}", c.peak_depth));
    }
    println!("Full {clock}: 250 ms toggle, 200 ms double tap without off, 500 ms hold, 40 ms step, 3 s local presets, remote toggle; factory ISR/dimmer bytes unchanged");
    full_timing(image, clock)?;
    full_minimum(image, clock)?;
    Ok(())
}

fn full_minimum(image: &[u16], clock: u32) -> Result<(), String> {
    for period in [66_667, 80_000] {
        for remote_origin in [false, true] {
            let mut c = Cpu::full();
            c.board.eeprom[..4].copy_from_slice(&ID);
            until(&mut c, image, 1_000_000, |x| x.pc == MAIN)?;
            let mut edge = Some(c.cycles + period / 8);
            full_run(&mut c, image, 350, clock, 2048, &mut edge, period)?;
            let next_seq = if remote_origin {
                remote_action(&mut c, image, 1, 0x49, &mut edge, period)?;
                full_run(&mut c, image, 60, clock, 2048, &mut edge, period)?;
                for i in 1..=20 {
                    remote_action(&mut c, image, i + 1, 0x45, &mut edge, period)?;
                }
                22
            } else {
                full_run(&mut c, image, 520, clock, 1800, &mut edge, period)?;
                full_run(&mut c, image, 200, clock, 2048, &mut edge, period)?;
                1
            };
            verify_level(&c, 20, "minimum active level 20")?;
            let base = c;
            let base_edge = edge;
            for offset in 0..12 {
                let mut c = base.clone();
                let mut edge = base_edge;
                full_run(&mut c, image, offset, clock, 2048, &mut edge, period)?;
                if remote_origin {
                    for seq in next_seq..=next_seq + 10 {
                        remote_action(&mut c, image, seq, 0x45, &mut edge, period)?;
                    }
                }
                full_run(&mut c, image, 140, clock, 2048, &mut edge, period)?;
                verify_level(&c, 20, "remote/local minimum clamp")?;
                if c.ram[REQUEST] != 20 || c.ram[0x63] != 20 {
                    return Err(format!("minimum state at {period}/{remote_origin}/{offset}: request {}, memory {}", c.ram[REQUEST], c.ram[0x63]));
                }
                full_run(&mut c, image, 80, clock, 1800, &mut edge, period)?;
                full_run(&mut c, image, 450, clock, 2048, &mut edge, period)?;
                if c.ram[LEVEL] != 0 || c.ram[REQUEST] != 0 {
                    return Err(format!("minimum local tap did not turn off at {period}/{remote_origin}/{offset}"));
                }
                verify_level(&c, 0, "explicit off at minimum")?;
                full_run(&mut c, image, 80, clock, 1800, &mut edge, period)?;
                full_run(&mut c, image, 450, clock, 2048, &mut edge, period)?;
                let before = c.board.rises;
                full_run(&mut c, image, 100, clock, 2048, &mut edge, period)?;
                verify_level(&c, 20, "local recall of minimum")?;
                if c.ram[REQUEST] != 20 || c.ram[0x63] != 20 || (period == 80_000 && c.board.rises - before < 9) {
                    return Err(format!("minimum recall at {period}/{remote_origin}/{offset}: request {}, memory {}, rises {}",
                        c.ram[REQUEST], c.ram[0x63], c.board.rises - before));
                }
                let up_seq = if remote_origin { next_seq + 11 } else { 1 };
                remote_action(&mut c, image, up_seq, 0x44, &mut edge, period)?;
                full_run(&mut c, image, 100, clock, 2048, &mut edge, period)?;
                verify_level(&c, 21, "remote up after minimum clamp")?;
            }
            println!("Full {clock}: {}-origin minimum 20, explicit off and recall at {period}, offsets 0..11 ms", if remote_origin { "remote" } else { "touch" });
        }
    }
    Ok(())
}

fn full_timing(image: &[u16], clock: u32) -> Result<(), String> {
    let mut c = Cpu::full();
    c.board.eeprom[..4].copy_from_slice(&ID);
    until(&mut c, image, 1_000_000, |x| x.pc == MAIN)?;
    let mut edge = Some(c.cycles + 100);
    full_run(&mut c, image, 300, clock, 2048, &mut edge, 80_000)?;
    full_tap(&mut c, image, clock, &mut edge, 80_000)?;
    verify_level(&c, 40, "full timing fixture")?;
    let start = c.cycles;
    for _ in 0..650 {
        full_run(&mut c, image, 1, clock, 1800, &mut edge, 80_000)?;
        if c.ram[REQUEST] != 40 {
            break;
        }
    }
    let onset = c.cycles - start;
    if c.ram[REQUEST] != 41 || !(490..=520).contains(&(onset * 1_000 / u64::from(clock))) {
        return Err(format!("full exact hold onset {} cycles, request {}", onset, c.ram[REQUEST]));
    }
    let start = c.cycles;
    for _ in 0..70 {
        full_run(&mut c, image, 1, clock, 1800, &mut edge, 80_000)?;
        if c.ram[REQUEST] != 41 {
            break;
        }
    }
    let step = c.cycles - start;
    if c.ram[REQUEST] != 42 || !(35..=45).contains(&(step * 1_000 / u64::from(clock))) {
        return Err(format!("full exact step {} cycles, request {}", step, c.ram[REQUEST]));
    }
    full_run(&mut c, image, 100, clock, 2048, &mut edge, 80_000)?;
    full_run(&mut c, image, 80, clock, 1800, &mut edge, 80_000)?;
    full_run(&mut c, image, 200, clock, 2048, &mut edge, 80_000)?;
    full_run(&mut c, image, 80, clock, 1800, &mut edge, 80_000)?;
    let mut preset_start = None;
    for _ in 0..150 {
        full_run(&mut c, image, 1, clock, 2048, &mut edge, 80_000)?;
        if c.ram[0x6a] | c.ram[0x6b] != 0 {
            preset_start = Some(c.cycles);
            break;
        }
    }
    let start = preset_start.ok_or("full exact preset did not start")?;
    for _ in 0..3_200 {
        full_run(&mut c, image, 1, clock, 2048, &mut edge, 80_000)?;
        if c.ram[0x6a] | c.ram[0x6b] == 0 {
            break;
        }
    }
    let preset = c.cycles - start;
    if c.ram[0x6a] | c.ram[0x6b] != 0 || !(2_900..=3_100).contains(&(preset * 1_000 / u64::from(clock))) {
        return Err(format!("full exact preset {} cycles, timer {:02X}{:02X}", preset, c.ram[0x6b], c.ram[0x6a]));
    }
    println!("Full {clock}: measured hold {:.2} ms, step {:.2} ms, preset {:.2} ms",
        onset as f64 * 1_000.0 / f64::from(clock), step as f64 * 1_000.0 / f64::from(clock), preset as f64 * 1_000.0 / f64::from(clock));
    Ok(())
}

pub fn full_faults(stock: &[u16], clock: u32) -> Result<(), String> {
    let image = crate::full::build(stock, clock)?;
    full_fault_image(stock, clock, &image)
}

pub fn full_fault_image(stock: &[u16], clock: u32, image: &[u16]) -> Result<(), String> {
    if image != crate::full::build(stock, clock)?.as_slice() {
        return Err("saved full candidate does not match its stock/8M build".into());
    }
    let period = if clock == 8_000_000 { 80_000 } else { 40_000 };
    let mut c = Cpu::full();
    c.board.eeprom[..4].copy_from_slice(&ID);
    let eeprom = c.board.eeprom;
    until(&mut c, &image, 1_000_000, |x| x.pc == MAIN)?;
    let mut edge = Some(c.cycles + 100);
    full_run(&mut c, &image, 300, clock, 2048, &mut edge, period)?;
    full_tap(&mut c, &image, clock, &mut edge, period)?;
    verify_level(&c, 40, "full fault fixture")?;
    let mut stalled = c.clone();
    let mut stalled_edge = edge;
    stalled.board.stalled_touch = true;
    full_run(&mut stalled, &image, 250, clock, 1800, &mut stalled_edge, period)?;
    if stalled.ram[0x6f] & 1 == 0 || stalled.ram[REQUEST] != 0 || stalled.ram[5] & 8 != 0 {
        return Err("full touch stall did not latch off".into());
    }
    println!("Full {clock}: touch stall latched off");
    local_preset(&mut c, image, 60, &mut edge, period)?;
    verify_level(&c, 60, "full missing-sync fixture")?;
    edge = None;
    full_run(&mut c, &image, 300, clock, 2048, &mut edge, period)?;
    if c.ram[5] & 8 != 0 || c.ram[0x26] | c.ram[0x27] != 0 {
        return Err(format!("BLOCKER: full on-state missing-sync leaves PA3={} timer {:02X}{:02X}", c.ram[5] & 8 != 0, c.ram[0x27], c.ram[0x26]));
    }
    if c.board.eeprom != eeprom {
        return Err("full fault fixture changed EEPROM".into());
    }
    println!("Full {clock}: missing sync shut down output");
    for period in [63_334, 66_667, 70_000, 76_000, 80_000, 84_000] {
        let mut sync = Cpu::full();
        sync.board.eeprom[..4].copy_from_slice(&ID);
        until(&mut sync, image, 1_000_000, |x| x.pc == MAIN)?;
        let mut edge = Some(sync.cycles + 100);
        full_run(&mut sync, image, 300, clock, 2048, &mut edge, period)?;
        local_preset(&mut sync, image, 90, &mut edge, period)?;
        verify_level(&sync, 90, "full max sync fixture")?;
        full_run(&mut sync, image, 500, clock, 2048, &mut edge, period)?;
        if sync.ram[0x6f] & 1 != 0 || sync.ram[REQUEST] != 90 {
            return Err(format!("full max 90 falsely latched at {period}: flags {:02X}, request {}", sync.ram[0x6f], sync.ram[REQUEST]));
        }
        edge = None;
        full_run(&mut sync, image, 250, clock, 2048, &mut edge, period)?;
        if sync.ram[0x6f] & 9 != 1 || sync.ram[REQUEST] != 0 || sync.ram[5] & 8 != 0 || sync.ram[0x26] | sync.ram[0x27] != 0 {
            return Err(format!("full missing sync at {period} did not latch off"));
        }
        let mut single = sync.clone();
        let before = single.board.rises;
        single.ram[12] |= 4;
        let mut no_edge = None;
        full_run(&mut single, image, 150, clock, 2048, &mut no_edge, period)?;
        if single.ram[0x6f] & 1 == 0 || single.ram[REQUEST] != 0 || single.board.rises != before {
            return Err(format!("single edge recovered output at {period}: flags {:02X}, request {}, rises {}", single.ram[0x6f], single.ram[REQUEST], single.board.rises - before));
        }
        single.ram[12] |= 4;
        full_run(&mut single, image, 150, clock, 2048, &mut no_edge, period)?;
        if single.ram[0x6f] & 1 == 0 || single.ram[REQUEST] != 0 || single.board.rises != before {
            return Err(format!("widely spaced second edge recovered output at {period}: flags {:02X}, request {}, rises {}", single.ram[0x6f], single.ram[REQUEST], single.board.rises - before));
        }
        let mut combined = sync.clone();
        let mut no_edge = None;
        combined.board.stalled_touch = true;
        full_run(&mut combined, image, 220, clock, 2048, &mut no_edge, period)?;
        if combined.ram[0x6f] & 9 != 9 {
            return Err(format!("combined sync/sensor fault did not retain sensor flag at {period}: {:02X}", combined.ram[0x6f]));
        }
        combined.board.stalled_touch = false;
        full_run(&mut combined, image, 100, clock, 2048, &mut no_edge, period)?;
        let mut train = Some(combined.cycles + 100);
        full_run(&mut combined, image, 250, clock, 2048, &mut train, period)?;
        let before = combined.board.rises;
        for _ in 0..10 {
            let mut next = train.unwrap_or(combined.cycles);
            linked_send(&mut combined, image, 4, 0x44, &mut next, period)?;
            train = Some(next);
            full_run(&mut combined, image, 10, clock, 2048, &mut train, period)?;
        }
        if combined.ram[0x6f] & 9 != 9 || combined.ram[REQUEST] != 0 || combined.ram[LEVEL] != 0 || combined.board.rises != before {
            return Err(format!("sensor fault was cleared by sync recovery or remote command at {period}: flags {:02X}/{:02X}, request {}, level {}, rises {}",
                combined.ram[0x6f], combined.ram[0x68], combined.ram[REQUEST], combined.ram[LEVEL], combined.board.rises - before));
        }
        println!("Full {clock}: single/150 ms-spaced edges and 1/5/13/15/17/20 ms gaps stay off; normal train recovers; local cancel and combined sensor fault persist at {period}");
        for gap in [1, 5, 13, 15, 17, 20] {
            let mut spaced = sync.clone();
            let before = spaced.board.rises;
            spaced.ram[12] |= 4;
            let mut no_edge = None;
            full_run(&mut spaced, image, gap, clock, 2048, &mut no_edge, period)?;
            spaced.ram[12] |= 4;
            full_run(&mut spaced, image, 150, clock, 2048, &mut no_edge, period)?;
            if spaced.ram[0x6f] & 1 == 0 || spaced.ram[REQUEST] != 0 || spaced.board.rises != before {
                return Err(format!("invalid edge gap {gap} ms recovered at {period}: flags {:02X}, request {}, rises {}",
                    spaced.ram[0x6f], spaced.ram[REQUEST], spaced.board.rises - before));
            }
        }
        for pattern in [&[7][..], &[13][..], &[15][..], &[7, 15][..]] {
            let mut train = sync.clone();
            let before = train.board.rises;
            let mut no_edge = None;
            for i in 0..12 {
                train.ram[12] |= 4;
                full_run(&mut train, image, pattern[i % pattern.len()], clock, 2048, &mut no_edge, period)?;
            }
            if train.ram[0x6f] & 1 == 0 || train.ram[REQUEST] != 0 || train.board.rises != before {
                return Err(format!("out-of-band train {pattern:?} recovered at {period}: flags {:02X}, request {}, rises {}",
                    train.ram[0x6f], train.ram[REQUEST], train.board.rises - before));
            }
        }
        let mut close = sync.clone();
        close.ram[12] |= 4;
        let mut no_edge = None;
        let gap = if period == 63_334 { 8 } else if period == 66_667 { 9 } else { 10 };
        full_run(&mut close, image, gap, clock, 2048, &mut no_edge, period)?;
        if close.ram[0x50] != 2 || close.ram[0x6f] & 1 == 0 {
            return Err(format!("first close edge did not arm recovery: edge {}, flags {:02X}/{:02X}", close.ram[0x50], close.ram[0x6f], close.ram[0x68]));
        }
        close.ram[12] |= 4;
        full_run(&mut close, image, gap, clock, 2048, &mut no_edge, period)?;
        if close.ram[0x50] != 1 || close.ram[0x6f] & 1 == 0 {
            return Err(format!("second close edge did not remain armed: edge {}, flags {:02X}/{:02X}", close.ram[0x50], close.ram[0x6f], close.ram[0x68]));
        }
        close.ram[12] |= 4;
        full_run(&mut close, image, 1, clock, 2048, &mut no_edge, period)?;
        if close.ram[0x6f] & 1 != 0 || close.ram[0x68] & 4 != 0 || close.ram[REQUEST] != 90 {
            return Err(format!("third close edge did not immediately recover: edge {}, flags {:02X}/{:02X}, request {}, elapsed {:02X}{:02X}", close.ram[0x50], close.ram[0x6f], close.ram[0x68], close.ram[REQUEST], close.ram[0x6d], close.ram[0x6c]));
        }
        if close.ram[0x50] != 0 {
            return Err(format!("third close edge left recovery counter {}", close.ram[0x50]));
        }
        let mut train = Some(close.cycles + period);
        for n in 0..10 {
            full_run(&mut close, image, 10, clock, 2048, &mut train, period)?;
            if close.ram[REQUEST] != 90 || close.ram[0x6f] & 1 != 0 {
                return Err(format!("close-edge recovery relatched at {period} step {n}: flags {:02X}/{:02X}, request {}, edge {}, elapsed {:02X}{:02X}, option {:02X}, inten {:02X}",
                    close.ram[0x6f], close.ram[0x68], close.ram[REQUEST], close.ram[0x50], close.ram[0x6d], close.ram[0x6c], close.ram[0x81], close.ram[0x0b]));
            }
        }
        if close.ram[LEVEL] != 90 || close.ram[REQUEST] != 90 {
            return Err(format!("two close edges restore max: flags {:02X}/{:02X}, request {}, level {}, edge {}, elapsed {:02X}{:02X}, option {:02X}",
                close.ram[0x6f], close.ram[0x68], close.ram[REQUEST], close.ram[LEVEL], close.ram[0x50], close.ram[0x6d], close.ram[0x6c], close.ram[0x81]));
        }
        verify_level(&close, 90, "two close edges restore max")?;
        let mut cancel = sync.clone();
        let mut no_edge = None;
        full_run(&mut cancel, image, 80, clock, 1800, &mut no_edge, period)?;
        full_run(&mut cancel, image, 450, clock, 2048, &mut no_edge, period)?;
        let mut train = Some(cancel.cycles + 100);
        full_run(&mut cancel, image, 150, clock, 2048, &mut train, period)?;
        if cancel.ram[0x6f] & 1 != 0 || cancel.ram[REQUEST] != 0 || cancel.ram[LEVEL] != 0 || cancel.ram[0x63] != 90 {
            return Err(format!("local tap did not cancel pending restore at {period}: flags {:02X}/{:02X}, request {}, level {}, memory {}", cancel.ram[0x6f], cancel.ram[0x68], cancel.ram[REQUEST], cancel.ram[LEVEL], cancel.ram[0x63]));
        }
        full_tap(&mut cancel, image, clock, &mut train, period)?;
        verify_level(&cancel, 90, "local recall after canceled restore")?;
        let mut remote_cancel = sync.clone();
        for _ in 0..10 {
            remote_cancel.board.enqueue(&[0xdd, ID[0], ID[1], ID[2], ID[3], 1, 0x49, 0], false)?;
            full_run(&mut remote_cancel, image, 10, clock, 2048, &mut no_edge, period)?;
        }
        if remote_cancel.ram[0x39] != 1 || remote_cancel.ram[0x68] & 32 == 0 {
            return Err(format!("remote off not accepted during outage {period}: seq {}, cancel {:02X}, packets {}", remote_cancel.ram[0x39], remote_cancel.ram[0x68], remote_cancel.board.packets));
        }
        let before = remote_cancel.board.rises;
        let mut train = Some(remote_cancel.cycles + 100);
        full_run(&mut remote_cancel, image, 150, clock, 2048, &mut train, period)?;
        if remote_cancel.ram[0x39] != 1 || remote_cancel.ram[0x6f] & 1 != 0
            || remote_cancel.ram[0x63] != 90 || remote_cancel.board.rises != before {
            return Err(format!("remote toggle did not cancel restore at {period}: seq {}, memory {}, flags {:02X}, rises {}", remote_cancel.ram[0x39], remote_cancel.ram[0x63], remote_cancel.ram[0x6f], remote_cancel.board.rises - before));
        }
        verify_level(&remote_cancel, 0, "remote off during missing sync")?;
        remote_action(&mut remote_cancel, image, 2, 0x49, &mut train, period)?;
        verify_level(&remote_cancel, 90, "remote recall after canceled restore")?;
        let fault_base = sync.clone();
        edge = Some(sync.cycles + 100);
        full_run(&mut sync, image, 100, clock, 2048, &mut edge, period)?;
        if sync.ram[0x6f] & 1 != 0 || sync.ram[0x68] & 4 != 0 || sync.ram[REQUEST] != 90 {
            return Err(format!("full missing sync at {period} did not recover 90: flags {:02X}/{:02X}, request {}, level {}, timer {:02X}{:02X}, option {:02X}, edge count {}, memory {}, inten {:02X}",
                sync.ram[0x6f], sync.ram[0x68], sync.ram[REQUEST], sync.ram[LEVEL], sync.ram[0x27], sync.ram[0x26], sync.ram[0x81], sync.ram[0x50], sync.ram[0x63], sync.ram[0x0b]));
        }
        verify_level(&sync, 90, "full max sync recovery")?;
        for phase in 0..12 {
            let mut recovery = fault_base.clone();
            let mut edge = Some(recovery.cycles + phase * u64::from(clock / 1000));
            full_run(&mut recovery, image, 300, clock, 2048, &mut edge, period)?;
            if recovery.ram[0x6f] & 1 != 0 || recovery.ram[REQUEST] != 90 {
                return Err(format!("full recovery at {period} phase {phase} ms failed: flags {:02X}, request {}", recovery.ram[0x6f], recovery.ram[REQUEST]));
            }
        }
        for phase in [0, period / 4, period / 2, 3 * period / 4] {
            let mut stable = sync.clone();
            let mut edge = Some(stable.cycles + phase);
            full_run(&mut stable, image, 500, clock, 2048, &mut edge, period)?;
            if stable.ram[0x6f] & 1 != 0 || stable.ram[REQUEST] != 90 {
                return Err(format!("full max 90 falsely latched at {period} phase {phase}"));
            }
        }
        println!("Full {clock}: max 90 survives regular edges; missing sync latches off and returning edges restore 90 at {period}");
    }
    let mut sensor = Cpu::full();
    sensor.board.eeprom[..4].copy_from_slice(&ID);
    until(&mut sensor, image, 1_000_000, |x| x.pc == MAIN)?;
    let mut edge = Some(sensor.cycles + 100);
    full_run(&mut sensor, image, 300, clock, 2048, &mut edge, period)?;
    local_preset(&mut sensor, image, 90, &mut edge, period)?;
    verify_level(&sensor, 90, "sensor indication fixture")?;
    sensor.board.stalled_touch = true;
    full_run(&mut sensor, image, 250, clock, 2048, &mut edge, period)?;
    if sensor.ram[0x6f] & 9 != 9 {
        return Err("sensor stall did not set the distinct sensor fault".into());
    }
    sensor.board.stalled_touch = false;
    full_run(&mut sensor, image, 100, clock, 2048, &mut edge, period)?;
    let before = sensor.board.rises;
    sensor.board.enqueue(&[0xee, ID[0], ID[1], ID[2], ID[3], 4, 0, 0], false)?;
    radio_until(&mut sensor, image, 1_000_000, |x| x.pc == MAIN && x.board.radio[97] & 0x40 == 0)?;
    full_run(&mut sensor, image, 200, clock, 2048, &mut edge, period)?;
    if sensor.board.rises != before || sensor.ram[0x6f] & 9 != 9 || sensor.seen[0x4fc] {
        return Err(format!("sensor fault allowed indication: rises {}, flags {:02X}", sensor.board.rises - before, sensor.ram[0x6f]));
    }
    println!("Full {clock}: sensor fault overrides held-pair indication");
    let mut stock_rises = None;
    for (name, program, linked) in [("stock", stock, false), ("full", image, true)] {
        let mut off = if linked { Cpu::full() } else { Cpu::receiver() };
        off.board.eeprom[..4].copy_from_slice(&ID);
        until(&mut off, program, 1_000_000, |x| x.pc == MAIN)?;
        let mut edge = None;
        full_run(&mut off, program, 300, clock, 2048, &mut edge, period)?;
        full_run(&mut off, program, 80, clock, 1800, &mut edge, period)?;
        full_run(&mut off, program, 650, clock, 2048, &mut edge, period)?;
        let before = off.board.rises;
        edge = Some(off.cycles + 100);
        full_run(&mut off, program, 200, clock, 2048, &mut edge, period)?;
        let rises = off.board.rises - before;
        if let Some(expected) = stock_rises {
            if rises.abs_diff(expected) > 3 {
                return Err(format!("off-state missing-sync recovery differs from stock: stock {expected}, full {rises} rises"));
            }
        } else {
            stock_rises = Some(rises);
        }
        if rises == 0 {
            return Err(format!("{name} off-state missing-sync fixture did not reproduce stock recovery"));
        }
        println!("Full {clock}: off-state tap during missing sync, then restore: {name} {rises} PA3 rises (stock-compatible limitation)");
    }
    Ok(())
}

// Measure the actual channel selected by the SPI code, not just the RAM
// channel table. A pending TP0 transfer and an idle sender take different
// paths into the stock touch handler.
fn radio_hopping(p: &[u16], mut c: Cpu, period: u64, latency: u32) -> Result<u64, String> {
    c.board.eeprom[..4].copy_from_slice(&ID);
    c.board.touch_latency = latency;
    until(&mut c, p, 1_000_000, |x| x.pc == MAIN)?;
    let mut edge = Some(c.cycles + period / 8);
    full_run(&mut c, p, 300, 8_000_000, 2048, &mut edge, period)?;
    let mut next = edge.unwrap();
    let mut dwell = 0;
    let mut entered = [0; 2];
    let mut returns = 0;
    let end = c.cycles + 400 * 8000;
    while c.cycles < end {
        if c.cycles >= next {
            c.ram[12] |= 4;
            next += period;
        }
        let pc = c.pc;
        let bank = c.ram[3] & 0x60;
        let ready = c.ram[5] & 1 != 0 && c.ram[0x85] & 1 == 0 && c.board.radio[15] == 0xa6;
        let before = c.cycles;
        c.step(p)?;
        if ready {
            dwell += c.cycles - before;
        }
        if c.pc == 4 {
            continue;
        }
        if pc == 0x3e2 {
            match bank {
                0 => entered[0] += 1,
                0x40 => entered[1] += 1,
                _ => return Err(format!("unexpected touch entry bank bits {bank:02X}")),
            }
        }
        if pc == 0x3e3 {
            if bank != 0 {
                return Err(format!("radio scheduler resumed with STATUS bank bits {bank:02X}"));
            }
            returns += 1;
        }
    }
    if entered[0] == 0 || entered[1] < 60 || returns < 90 || !c.seen[0x2a5]
        || c.channel_indices != 7 || !(110 * 8000..=155 * 8000).contains(&dwell)
    {
        return Err(format!("radio hop {period}/{latency}: entries {entered:?}, returns {returns}, channels {:03b}, dwell {dwell} cycles", c.channel_indices));
    }
    Ok(dwell)
}

fn radio_during_debounce(image: &[u16], period: u64, latency: u32) -> Result<(), String> {
    let mut idle = Cpu::full();
    idle.board.eeprom[..4].copy_from_slice(&ID);
    idle.board.touch_latency = latency;
    until(&mut idle, image, 1_000_000, |x| x.pc == MAIN)?;
    let mut edge = Some(idle.cycles + period / 8);
    full_run(&mut idle, image, 500, 8_000_000, 2048, &mut edge, period)?;
    for samples in [1, 2] {
        let mut c = idle.clone();
        let mut edge = edge;
        for _ in 0..50 {
            full_run(&mut c, image, 1, 8_000_000, 1818, &mut edge, period)?;
            if c.ram[0x65] == 1 && c.ram[0x66] == samples { break; }
        }
        full_run(&mut c, image, 1, 8_000_000, 2048, &mut edge, period)?;
        if c.ram[0x65] != 1 || c.ram[0x66] != samples {
            return Err(format!("failed to reach debounce sample {samples} at {period}/{latency}"));
        }
        // Inject just before the next status read, not into an in-progress
        // retune (which intentionally flushes the FIFO).
        let mut commits = 0;
        let mut overlap = false;
        let mut next = edge.unwrap();
        let deadline = c.cycles + 80_000;
        while c.pc != 0x433 && c.cycles < deadline {
            if c.cycles >= next {
                c.ram[12] |= 4;
                next += period;
            }
            c.step(image)?;
        }
        if c.pc != 0x433 {
            return Err("no radio poll during touch debounce".into());
        }
        let first = c.cycles;
        for copy in 0..5 {
            c.board.enqueue(&[0xdd, ID[0], ID[1], ID[2], ID[3], 1, 0x49, 0], false)?;
            while c.cycles < first + (copy + 1) * 80_000 {
                if c.cycles >= next {
                    c.ram[12] |= 4;
                    next += period;
                }
                let pc = c.pc;
                c.step(image)?;
                if pc == 0x18b && c.pc == 0x18c {
                    commits += 1;
                    overlap = c.ram[0x65] == 1 && c.ram[0x66] == samples;
                }
            }
        }
        let mut edge = Some(next);
        full_run(&mut c, image, 450, 8_000_000, 2048, &mut edge, period)?;
        if !overlap || commits != 1 || c.board.packets != 5 || c.ram[REQUEST] != 40
            || c.ram[0x65] != 1 || c.board.rises == 0
        {
            return Err(format!("radio debounce {samples} at {period}/{latency}: overlap {overlap}, commits {commits}, reads {}, request {}, phase {}, rises {}",
                c.board.packets, c.ram[REQUEST], c.ram[0x65], c.board.rises));
        }
        verify_level(&c, 40, "accepted toggle after touch noise and four repeats")?;
    }
    Ok(())
}

fn remote_toggle_checks(stock: &[u16], image: &[u16], period: u64, latency: u32) -> Result<(), String> {
    for (program, mut c, levels) in [
        (stock, Cpu::receiver(), [40, 60, 90, 0]),
        (image, Cpu::full(), [40, 0, 40, 0]),
    ] {
        c.board.eeprom[..4].copy_from_slice(&ID);
        c.board.touch_latency = latency;
        let mut edge = Some(period / 8);
        full_run(&mut c, program, 500, 8_000_000, 2048, &mut edge, period)?;
        for (seq, expected) in [254, 255, 0, 1].into_iter().zip(levels) {
            let mut next = edge.unwrap();
            linked_send(&mut c, program, seq, 0x49, &mut next, period)?;
            if c.ram[0x39] != seq {
                return Err(format!("first button frame not received at {period}/{seq}"));
            }
            verify_level(&c, expected, "immediate remote button dispatch")?;
            edge = Some(next);
            full_run(&mut c, program, 12, 8_000_000, 2048, &mut edge, period)?;
            let before = c.board.rises;
            remote_action(&mut c, program, seq, 0x49, &mut edge, period)?;
            verify_level(&c, expected, "remote retries must not repeat a press")?;
            if (c.board.rises != before) != (expected != 0) {
                return Err(format!("unexpected output after remote retries at {period}/{seq}"));
            }
        }
    }

    let mut c = Cpu::full();
    c.board.touch_latency = latency;
    c.board.eeprom[..4].copy_from_slice(&ID);
    let mut edge = Some(period / 8);
    full_run(&mut c, image, 500, 8_000_000, 2048, &mut edge, period)?;
    full_tap(&mut c, image, 8_000_000, &mut edge, period)?;
    verify_level(&c, 40, "local ON before remote click")?;
    for (seq, command, expected, memory) in [
        (1, 0x49, 0, 40), (2, 0x49, 40, 40), (3, 0x44, 41, 41),
        (4, 0x44, 42, 42), (5, 0x45, 41, 41), (6, 0x49, 0, 41),
        (7, 0x49, 41, 41),
    ] {
        remote_action(&mut c, image, seq, command, &mut edge, period)?;
        verify_level(&c, expected, "mixed remote click/dial")?;
        if c.ram[REQUEST] != expected || c.ram[0x63] != memory {
            return Err(format!("mixed gesture {seq}: request {}, memory {}", c.ram[REQUEST], c.ram[0x63]));
        }
    }
    for lit in [true, false] {
        if !lit {
            full_tap(&mut c, image, 8_000_000, &mut edge, period)?;
        }
        let original = if lit { 41 } else { 0 };
        let toggled = if lit { 0 } else { 41 };
        verify_level(&c, original, "before pairing")?;
        let mut held = c.clone();
        let mut train = edge;
        held.board.enqueue(&[0xee, ID[0], ID[1], ID[2], ID[3], 255, 0, 0], false)?;
        full_run(&mut held, image, 700, 8_000_000, 2048, &mut train, period)?;
        if !held.seen[0x4fc] || held.ram[0x39] != 255 || held.ram[0x43] == 0 {
            return Err("pairing feedback or release guard missing".into());
        }
        let mut repeated = held.clone();
        let mut repeated_train = train;
        for _ in 0..10 {
            if repeated.board.radio[97] & 64 == 0 {
                repeated.board.enqueue(&[0xee, ID[0], ID[1], ID[2], ID[3], 0, 0, 0], false)?;
            }
            full_run(&mut repeated, image, 10, 8_000_000, 2048, &mut repeated_train, period)?;
            if repeated.ram[0x39] == 0 { break; }
        }
        full_run(&mut repeated, image, 700, 8_000_000, 2048, &mut repeated_train, period)?;
        if repeated.ram[0x39] != 0 || repeated.ram[0x4f] != 0 || repeated.ram[0x43] == 0 {
            return Err(format!("second EE not received at {period}: seq {}, observed {}, guard {}", repeated.ram[0x39], repeated.ram[0x4f], repeated.ram[0x43]));
        }
        remote_action(&mut repeated, image, 1, 0x49, &mut repeated_train, period)?;
        if repeated.ram[0x39] != 1 || output(&repeated) != original || repeated.ram[0x63] != 41 {
            return Err(format!("second hold lit={lit} at {period}: seq {}, output {}, memory {}", repeated.ram[0x39], output(&repeated), repeated.ram[0x63]));
        }
        if lit {
            let mut dial = held.clone();
            let mut sync = train;
            remote_action(&mut dial, image, 0, 0x44, &mut sync, period)?;
            verify_level(&dial, 42, "dial immediately after pairing")?;
            remote_action(&mut dial, image, 1, 0x49, &mut sync, period)?;
            verify_level(&dial, 0, "click following intervening dial")?;
        }
        for (gap, seq, expected) in [(0, 0, original), (1200, 0, original), (0, 1, toggled), (1700, 0, toggled)] {
            let mut trial = held.clone();
            let mut sync = train;
            full_run(&mut trial, image, gap, 8_000_000, 2048, &mut sync, period)?;
            remote_action(&mut trial, image, seq, 0x49, &mut sync, period)?;
            if output(&trial) != expected || trial.ram[REQUEST] != expected || trial.ram[0x63] != 41
                || trial.ram[0x39] != seq || trial.board.eeprom != c.board.eeprom {
                return Err(format!("pairing release lit={lit} gap={gap} seq={seq}: output {}, request {}, memory {}", output(&trial), trial.ram[REQUEST], trial.ram[0x63]));
            }
            remote_action(&mut trial, image, seq + 1, 0x49, &mut sync, period)?;
            let next_target = if expected == 0 { 41 } else { 0 };
            verify_level(&trial, next_target, "first distinct press after release or lost release")?;
        }
    }
    println!("Remote {period}: stock presets vs immediate toggles, retries, wrap, local/dial recall and pairing-release loss pass");
    Ok(())
}

pub fn radio_image(stock: &[u16], image: &[u16]) -> Result<(), String> {
    if image != crate::full::build(stock, 8_000_000)?.as_slice() {
        return Err("saved receiver candidate does not match the exact 8M build".into());
    }
    for (period, latency) in [(66_667, 6000), (80_000, 8192)] {
        let reference = radio_hopping(stock, Cpu::receiver(), period, latency)?;
        let actual = radio_hopping(image, Cpu::full(), period, latency)?;
        if actual.abs_diff(reference) > 2 * 8000 {
            return Err(format!("channel 38 dwell differs: stock {reference}, full {actual} cycles"));
        }
        radio_during_debounce(image, period, latency)?;
        remote_toggle_checks(stock, image, period, latency)?;
        println!("Radio {period}/{latency}: channel 38 dwell stock {:.3} / full {:.3} ms per 400 ms; both debounce overlaps passed",
            reference as f64 / 8000., actual as f64 / 8000.);
    }
    for paired in [true, false] {
        let mut reference = Cpu::receiver();
        let mut candidate = Cpu::full();
        if paired {
            reference.board.eeprom[..4].copy_from_slice(&ID);
            candidate.board.eeprom[..4].copy_from_slice(&ID);
        }
        for (name, c, p) in [("stock", &mut reference, stock), ("full", &mut candidate, image)] {
            radio_until(c, p, 1_000_000, |x| x.pc == MAIN)?;
            if c.ram[0x20..0x24] != if paired { ID } else { [0xff; 4] } {
                return Err(format!("{name} radio boot EEPROM identity mismatch in synthetic {paired} fixture"));
            }
            radio_cycles(c, p, 2_000_000)?;
            radio_until(c, p, 100_000, |x| x.pc == MAIN)?;
            radio_until(c, p, 1_000_000, |x| x.pc == MAIN && x.ram[0x3e] == 0)
                .map_err(|e| format!("{name} radio transient counter did not settle: {e}"))?;
            if c.ram[0x20..0x24] != if paired { ID } else { [0xff; 4] } {
                return Err(format!("{name} radio identity changed during touch polling"));
            }
        }
        radio_state("boot", &reference, &candidate)?;
        if paired {
            let mut stock_case = reference.clone();
            let mut full_case = candidate.clone();
            for (name, c, p) in [("stock", &mut stock_case, stock), ("full", &mut full_case, image)] {
                c.board.enqueue(&[0xee, ID[0], ID[1], ID[2], ID[3], 1, 0, 0], false)?;
                radio_until(c, p, 12_000_000, |x| x.pc == 0x4ea)
                    .map_err(|e| format!("{name} paired dark indication: {e}"))?;
                let (visits, rises) = radio_indication(c, p)?;
                if visits != 6 || rises == 0 {
                    return Err(format!("{name} paired dark indication visited 04FC {visits}/6, rises {rises}"));
                }
            }
        }
        if !paired {
            let mut indication_rises = None;
            for (name, c, p) in [("stock", &mut reference, stock), ("full", &mut candidate, image)] {
                c.board.enqueue(&[0xee, ID[0], ID[1], ID[2], ID[3], 1, 0, 0], false)?;
                radio_until(c, p, 12_000_000, |x| x.pc == 0x4ea)
                    .map_err(|e| format!("{name} pairing fixture: {e}"))?;
                let (visits, rises) = radio_indication(c, p)?;
                if visits != 6 {
                    return Err(format!("{name} pairing indication visited 04FC {visits}/6"));
                }
                radio_until(c, p, 1_000_000, |x| x.pc == MAIN)
                    .map_err(|e| format!("{name} pairing return: {e}"))?;
                if c.board.eeprom[..4] != ID {
                    return Err(format!("{name} synthetic pairing packet did not initialize logical EEPROM"));
                }
                if let Some(expected) = indication_rises {
                    if rises.abs_diff(expected) > 1 {
                        return Err(format!("normal pairing indication differs: stock {expected}, full {rises} rises"));
                    }
                } else {
                    indication_rises = Some(rises);
                }
            }
            if indication_rises.unwrap_or(0) == 0 {
                return Err("normal pairing indication did not produce a stock pulse".into());
            }
            println!("Radio exact image: normal pairing indication {} rises in stock and candidate", indication_rises.unwrap_or(0));
            radio_state("pairing", &reference, &candidate)?;
        }
        for wrong in [true, false] {
            let mut stock_case = reference.clone();
            let mut full_case = candidate.clone();
            let mut latency = [0; 2];
            for (i, (name, c, p)) in [("stock", &mut stock_case, stock), ("full", &mut full_case, image)].into_iter().enumerate() {
                let prior_seq = c.ram[0x39];
                let id = if wrong { ID[0] ^ 1 } else { ID[0] };
                // Skip the release sequence after the simulated pairing hold.
                let seq = if paired { 1 } else { 3 };
                let start = c.cycles;
                c.board.enqueue(&[0xdd, id, ID[1], ID[2], ID[3], seq, 0x49, 0], false)?;
                radio_until(c, p, 1_000_000, |x| x.pc == MAIN && x.board.radio[97] & 0x40 == 0)
                    .map_err(|e| format!("{name} paired={paired} wrong={wrong}: {e}"))?;
                latency[i] = c.cycles - start;
                if wrong && c.ram[0x39] != prior_seq {
                    return Err(format!("{name} accepted a wrong synthetic radio identity"));
                }
                if !wrong {
                    verify_level(c, 40, &format!("{name} radio command"))?;
                    c.board.enqueue(&[0xdd, ID[0], ID[1], ID[2], ID[3], seq, 0x49, 0], false)?;
                    radio_until(c, p, 1_000_000, |x| x.pc == MAIN && x.board.radio[97] & 0x40 == 0)
                        .map_err(|e| format!("{name} duplicate: {e}"))?;
                    verify_level(c, 40, &format!("{name} duplicate radio command"))?;
                    if paired {
                        c.board.enqueue(&[0xee, ID[0], ID[1], ID[2], ID[3], 2, 0, 0], false)?;
                        radio_until(c, p, 12_000_000, |x| x.pc == 0x4ea)
                            .map_err(|e| format!("{name} paired lit indication: {e}"))?;
                        let (visits, _) = radio_indication(c, p)?;
                        if visits != 6 {
                            return Err(format!("{name} paired lit indication visited 04FC {visits}/6"));
                        }
                    }
                }
            }
            radio_state(if wrong { "wrong identity" } else { "paired command/duplicate" }, &stock_case, &full_case)?;
            if !wrong {
                println!("Radio exact image: {} FIFO-to-main latency stock {} / full {} CPU cycles", if paired { "paired" } else { "post-pairing" }, latency[0], latency[1]);
            }
        }
        println!("Radio exact image: {} fixture boot, FIFO, identity gate, command/duplicate and stock state match", if paired { "paired" } else { "unpaired/pairing" });
    }
    Ok(())
}

fn radio_indication(c: &mut Cpu, p: &[u16]) -> Result<(usize, u64), String> {
    let before = c.board.rises;
    let mut visits = 0;
    let end = c.cycles + 12_000_000;
    let mut edge = c.cycles + 80_000;
    while c.cycles < end {
        if c.pc == 0x4fc {
            visits += 1;
        }
        if c.cycles >= edge {
            c.ram[12] |= 4;
            edge += 80_000;
        }
        c.step(p).map_err(|e| format!("indication at {:04X}: {e}", c.pc))?;
        if c.pc == 0x504 {
            return Ok((visits, c.board.rises - before));
        }
    }
    Err(format!("indication timeout at {:04X}, visits {visits}", c.pc))
}

fn radio_cycles(c: &mut Cpu, p: &[u16], cycles: u64) -> Result<(), String> {
    let end = c.cycles + cycles;
    radio_until(c, p, cycles + 4, |x| x.cycles >= end)
}

fn radio_until(c: &mut Cpu, p: &[u16], budget: u64, condition: impl Fn(&Cpu) -> bool) -> Result<(), String> {
    let end = c.cycles + budget;
    let mut edge = c.cycles + 80_000;
    while c.cycles < end {
        if c.cycles >= edge {
            c.ram[12] |= 4;
            edge += 80_000;
        }
        c.step(p).map_err(|e| format!("radio at {:04X}: {e}", c.pc))?;
        if condition(c) {
            return Ok(());
        }
    }
    Err(format!("radio timeout PC {:04X}, packets {}, flags {:02X}/{:02X}", c.pc, c.board.packets, c.ram[11], c.ram[12]))
}

fn radio_state(context: &str, stock: &Cpu, candidate: &Cpu) -> Result<(), String> {
    // 3F is the stock-only preset index, 43 the retired touch state now
    // used to bound suppression of the handheld's pairing release.
    let fields = [0x20, 0x21, 0x22, 0x23, 0x39, 0x3d];
    for field in fields {
        if stock.ram[field] != candidate.ram[field] {
            return Err(format!("radio {context}: stock/candidate RAM {field:02X} differ {:02X}/{:02X}",
                stock.ram[field], candidate.ram[field]));
        }
        for (field, mask) in [(0x7a, 8), (0x0b, 0x83), (0x0c, 0x83)] {
            if stock.ram[field] & mask != candidate.ram[field] & mask {
                return Err(format!("radio {context}: stock/candidate RAM {field:02X} radio bits differ {:02X}/{:02X}",
                    stock.ram[field] & mask, candidate.ram[field] & mask));
            }
        }
    }
    if stock.board.radio != candidate.board.radio || stock.board.eeprom != candidate.board.eeprom
        || stock.ram[0x85] & 0x33 != candidate.ram[0x85] & 0x33 || stock.ram[5] & 0x33 != candidate.ram[5] & 0x33 {
        return Err(format!("radio {context}: stock/candidate radio registers, EEPROM or SPI GPIO differ"));
    }
    Ok(())
}

    fn diagnostic_safety(c: &Cpu, eeprom: &[u8; 128]) -> Result<(), String> {
        if (c.ram[0x85] | c.ram[5]) & 0x10 == 0 || c.ram[5] & 8 != 0 || c.ram[0x85] & 8 == 0 || c.ram[0x0b] != 0
            || c.ram[0x12] & 128 != 0 || c.ram[0x26] | c.ram[0x27] | c.ram[0x40] != 0
            || c.interrupts != 0 || c.board.rises != 0 || c.board.tx_frames != 0 || !c.board.tx_fifo.is_empty()
            || c.board.eeprom != *eeprom {
            return Err(format!("diagnostic safety violated at {:04X}: PA4 driven low {}, PA3 {}, TRISA {:02X}, PORTA {:02X}, INTEN {:02X}, TC0 {:02X}, timer {:02X}{:02X}, output {}, rises {}, TX {}, EEPROM changed {}",
                c.pc, (c.ram[0x85] | c.ram[5]) & 0x10 == 0, c.ram[5] & 8 != 0, c.ram[0x85], c.ram[5], c.ram[0x0b], c.ram[0x12],
                c.ram[0x27], c.ram[0x26], c.ram[0x40], c.board.rises, c.board.tx_frames, c.board.eeprom != *eeprom));
        }
        Ok(())
    }

    fn diagnostic_boot(c: &mut Cpu, image: &[u16], eeprom: &[u8; 128]) -> Result<(), String> {
        diagnostic_safety(c, eeprom)?;
        for _ in 0..1_000_000 {
            c.step(image).map_err(|e| format!("diagnostic boot at {:04X}: {e}", c.pc))?;
            diagnostic_safety(c, eeprom)?;
            if c.pc == 0x720 && c.ram[0x61] == 255 {
                return Ok(());
            }
        }
        Err(format!("diagnostic reset did not reach UI entry, PC {:04X}", c.pc))
    }

    fn diagnostic_run(c: &mut Cpu, p: &[u16], ms: u64, clock: u32, raw: u16, eeprom: &[u8; 128], edge: &mut Option<u64>, period: u64) -> Result<(), String> {
        let end = c.cycles + ms * u64::from(clock / 1000);
        c.board.touch_count = raw;
        while c.cycles < end {
            if let Some(next) = *edge {
                if c.cycles >= next {
                    c.ram[12] |= 4;
                    *edge = Some(next + period);
                }
            }
            c.step(p).map_err(|e| format!("diagnostic at {:04X}: {e}", c.pc))?;
            diagnostic_safety(c, eeprom)?;
        }
        Ok(())
    }

    fn diagnostic_tap(c: &mut Cpu, p: &[u16], clock: u32, eeprom: &[u8; 128], edge: &mut Option<u64>, period: u64) -> Result<(), String> {
        diagnostic_run(c, p, 80, clock, 1800, eeprom, edge, period)?;
        diagnostic_run(c, p, 400, clock, 2048, eeprom, edge, period)?;
        Ok(())
    }

    fn diagnostic_release_matrix(image: &[u16], clock: u32) -> Result<(), String> {
        let period = if clock == 8_000_000 { 80_000 } else { 40_000 };
        for baseline in [2040, 2048, 2056, 2304] {
            for delta in [0, 1, 4, 8, 10, 11] {
                let mut c = Cpu::diagnostic();
                c.board.eeprom[..4].copy_from_slice(&ID);
                let eeprom = c.board.eeprom;
                diagnostic_boot(&mut c, image, &eeprom)?;
                let mut edge = Some(c.cycles + 100);
                diagnostic_run(&mut c, image, 400, clock, baseline, &eeprom, &mut edge, period)?;
                diagnostic_run(&mut c, image, 80, clock, baseline - 230, &eeprom, &mut edge, period)?;
                if c.ram[0x6f] & 2 == 0 {
                    return Err(format!("release matrix baseline {baseline} delta {delta}: contact not detected"));
                }
                diagnostic_run(&mut c, image, 800, clock, baseline - delta, &eeprom, &mut edge, period)?;
                let actual = u16::from_le_bytes([c.ram[0x5c], c.ram[0x5d]]);
                if actual.abs_diff(baseline - delta) > 1 {
                    return Err(format!("release matrix baseline {baseline} delta {delta}: synthetic raw {}, internal raw {}", baseline - delta, actual));
                }
                let stable = u16::from_le_bytes([c.ram[0x60], c.ram[0x7e]]);
                let actual_delta = stable.saturating_sub(actual);
                if delta <= 8 {
                    if c.ram[0x6f] & 2 != 0 || c.ram[REQUEST] != 40
                        || stable != actual {
                        return Err(format!("release matrix baseline {baseline} delta {delta}: synthetic {}, internal {}, filter {:02X}, flags {:02X}, request {}, stable {:02X}{:02X}", baseline - delta, actual, c.ram[0x3c], c.ram[0x6f], c.ram[REQUEST], c.ram[0x7e], c.ram[0x60]));
                    }
                } else if actual_delta <= 10 {
                    if c.ram[0x6f] & 2 != 0 || c.ram[REQUEST] != 40 {
                        return Err(format!("release boundary baseline {baseline} synthetic delta {delta}, stable {stable}, internal {actual}, delta {actual_delta}: filter {:02X}, flags {:02X}, request {}", c.ram[0x3c], c.ram[0x6f], c.ram[REQUEST]));
                    }
                } else if c.ram[0x6f] & 2 == 0 || c.ram[REQUEST] < 10 {
                    return Err(format!("release boundary baseline {baseline} synthetic delta {delta}, stable {stable}, internal {actual}, delta {actual_delta}: difference above 10 did not preserve hold"));
                }
            }
        }
        println!("Diagnostic {clock}: 16-bit release boundaries 0/1/4/8/10 and 11-count hold passed at 2040/2048/2056/2304");
        Ok(())
    }

    pub fn diagnostic(stock: &[u16], clock: u32) -> Result<(), String> {
        let image = crate::diagnostic::build(stock, clock)?;
        diagnostic_image(stock, clock, &image)
    }

    pub fn diagnostic_image(stock: &[u16], clock: u32, image: &[u16]) -> Result<(), String> {
        if image != crate::diagnostic::build(stock, clock)?.as_slice() {
            return Err("saved diagnostic does not match its stock/clock build".into());
        }
        if image[0x004..=0x009] != stock[0x004..=0x009] || image[0x296..=0x2ef] != stock[0x296..=0x2ef] {
            return Err("diagnostic factory ISR bytes differ".into());
        }
        let mut c = Cpu::diagnostic();
        c.board.eeprom[..4].copy_from_slice(&ID);
        let eeprom = c.board.eeprom;
        diagnostic_boot(&mut c, &image, &eeprom)?;
        let period = if clock == 8_000_000 { 80_000 } else { 40_000 };
        let mut edge = Some(c.cycles + 100);
        diagnostic_run(&mut c, &image, 300, clock, 2048, &eeprom, &mut edge, period)?;
        diagnostic_tap(&mut c, &image, clock, &eeprom, &mut edge, period)?;
        if c.ram[REQUEST] != 40 {
            return Err(format!("diagnostic tap did not request 40 at clock {clock}: {}", c.ram[REQUEST]));
        }
        diagnostic_run(&mut c, &image, 250, clock, 1800, &eeprom, &mut edge, period)?;
        diagnostic_run(&mut c, &image, 400, clock, 2048, &eeprom, &mut edge, period)?;
        if c.ram[REQUEST] != 0 {
            return Err(format!("250 ms diagnostic press ramped instead of toggling at {clock}: {}", c.ram[REQUEST]));
        }
        diagnostic_tap(&mut c, &image, clock, &eeprom, &mut edge, period)?;
        if c.ram[REQUEST] != 40 {
            return Err("diagnostic did not restore 40".into());
        }
        diagnostic_run(&mut c, &image, 80, clock, 1800, &eeprom, &mut edge, period)?;
        diagnostic_run(&mut c, &image, 200, clock, 2048, &eeprom, &mut edge, period)?;
        if c.ram[REQUEST] != 40 {
            return Err(format!("200 ms double-tap gap blanked diagnostic request at {clock}"));
        }
        diagnostic_run(&mut c, &image, 80, clock, 1800, &eeprom, &mut edge, period)?;
        diagnostic_run(&mut c, &image, 50, clock, 2048, &eeprom, &mut edge, period)?;
        if c.ram[REQUEST] != 40 || c.ram[0x6a] | c.ram[0x6b] == 0 {
            return Err("200 ms diagnostic double tap did not enter presets".into());
        }
        diagnostic_run(&mut c, &image, 2_950, clock, 2048, &eeprom, &mut edge, period)?;
        if c.ram[0x6a] | c.ram[0x6b] == 0 {
            return Err("diagnostic preset expired before 2950 ms".into());
        }
        diagnostic_run(&mut c, &image, 100, clock, 2048, &eeprom, &mut edge, period)?;
        if c.ram[0x6a] | c.ram[0x6b] != 0 {
            return Err("diagnostic preset did not expire by 3050 ms".into());
        }
        diagnostic_run(&mut c, &image, 100, clock, 2048, &eeprom, &mut edge, period)?;
        if c.ram[0x3c] & 15 != 0 || c.ram[0x6f] & 2 != 0 {
            return Err(format!("diagnostic idle still reports contact: filter {:02X}, flags {:02X}, raw {:02X}{:02X}, baseline {:02X}{:02X}", c.ram[0x3c], c.ram[0x6f], c.ram[0x5d], c.ram[0x5c], c.ram[0x29], c.ram[0x28]));
        }
        let start = c.cycles;
        let mut first = None;
        let mut calls = 0;
        let end = c.cycles + 499 * u64::from(clock / 1000);
        c.board.touch_count = 1800;
        while c.cycles < end {
            if let Some(next) = edge {
                if c.cycles >= next {
                    c.ram[12] |= 4;
                    edge = Some(next + period);
                }
            }
            c.step(&image)?;
            diagnostic_safety(&c, &eeprom)?;
            if c.pc == 0x720 && c.ram[0x61] == 1 {
                first.get_or_insert(c.cycles);
                calls += 1;
            }
        }
        if c.ram[REQUEST] != 40 {
            return Err(format!("diagnostic hold ramped before 499 ms: request {}, phase {}, samples {}, filter {:02X}, flags {:02X}, first {:?}, calls {}, elapsed {}", c.ram[REQUEST], c.ram[0x65], c.ram[0x66], c.ram[0x3c], c.ram[0x6f], first.map(|x| x - start), calls, c.cycles - start));
        }
        diagnostic_run(&mut c, &image, 21, clock, 1800, &eeprom, &mut edge, period)?;
        if c.ram[REQUEST] != 41 {
            return Err(format!("diagnostic hold did not start near 500 ms: {}", c.ram[REQUEST]));
        }
        diagnostic_run(&mut c, &image, 40, clock, 1800, &eeprom, &mut edge, period)?;
        if c.ram[REQUEST] != 42 {
            return Err(format!("diagnostic 40 ms ramp step failed: {}", c.ram[REQUEST]));
        }
        diagnostic_run(&mut c, &image, 100, clock, 2048, &eeprom, &mut edge, period)?;
        if c.cycles - start < 660 * u64::from(clock / 1000) {
            return Err("diagnostic hold fixture ended too early".into());
        }
        edge = None;
        diagnostic_run(&mut c, &image, 300, clock, 2048, &eeprom, &mut edge, period)?;
        if c.ram[0x6f] & 1 != 0 {
            return Err("diagnostic edge loss latched a UI fault".into());
        }
        let mut no_edge = Cpu::diagnostic();
        no_edge.board.eeprom[..4].copy_from_slice(&ID);
        diagnostic_boot(&mut no_edge, &image, &eeprom)?;
        let mut none = None;
        diagnostic_run(&mut no_edge, &image, 300, clock, 2048, &eeprom, &mut none, period)?;
        diagnostic_tap(&mut no_edge, &image, clock, &eeprom, &mut none, period)?;
        if no_edge.ram[REQUEST] != 40 || no_edge.ram[0x6f] & 1 != 0 {
            return Err("diagnostic startup without edges failed".into());
        }
        let mut continuous = Cpu::diagnostic();
        continuous.board.eeprom[..4].copy_from_slice(&ID);
        diagnostic_boot(&mut continuous, &image, &eeprom)?;
        let mut edge = Some(continuous.cycles + 100);
        diagnostic_run(&mut continuous, &image, 300, clock, 2048, &eeprom, &mut edge, period)?;
        diagnostic_tap(&mut continuous, &image, clock, &eeprom, &mut edge, period)?;
        for _ in 0..4 {
            continuous.ram[0x7a] |= 0x40;
            diagnostic_run(&mut continuous, &image, 1_000, clock, 1800, &eeprom, &mut edge, period)?;
            if continuous.ram[0x6f] & 2 == 0 {
                return Err(format!("diagnostic lost continuous contact through recalibration: filter {:02X}, flags {:02X}, raw {:02X}{:02X}, baseline {:02X}{:02X}, scans {}", continuous.ram[0x3c], continuous.ram[0x6f], continuous.ram[0x5d], continuous.ram[0x5c], continuous.ram[0x29], continuous.ram[0x28], continuous.board.scans));
            }
        }
        diagnostic_run(&mut continuous, &image, 500, clock, 1800, &eeprom, &mut edge, period)?;
        if continuous.ram[REQUEST] != 90 {
            return Err(format!("continuous diagnostic contact did not reach 90: {}", continuous.ram[REQUEST]));
        }
        continuous.board.stalled_touch = true;
        diagnostic_run(&mut continuous, &image, 200, clock, 1800, &eeprom, &mut edge, period)?;
        if continuous.ram[0x6f] & 1 == 0 || continuous.ram[0x68] & 4 == 0 || continuous.ram[REQUEST] != 0 {
            return Err(format!("diagnostic touch stall did not latch UI fault: flags {:02X}, UI {:02X}, request {}", continuous.ram[0x6f], continuous.ram[0x68], continuous.ram[REQUEST]));
        }
        continuous.board.stalled_touch = false;
        diagnostic_run(&mut continuous, &image, 200, clock, 2048, &eeprom, &mut edge, period)?;
        if continuous.ram[0x6f] & 1 == 0 || continuous.ram[REQUEST] != 0 {
            return Err("diagnostic touch fault did not remain latched".into());
        }
        diagnostic_release_matrix(image, clock)?;
        println!("Diagnostic {clock}: 250 ms toggles, 200 ms double tap, 500 ms hold, 40 ms step, 3 s presets; continuous recalibration, edge loss and touch stall checked; factory ISR byte-identical; PA4 never driven low from reset; no output/TX/EEPROM activity");
        Ok(())
    }

fn linked_rest(mut c: Cpu, target: &[u16]) -> Result<(), String> {
    verify_level(&c, 0, "linked startup")?;
    let mut edge = c.cycles + 40_000;
    linked_scan(&mut c, &target, 2048, 32, &mut edge, 40_000)?;
    verify_level(&c, 0, "linked idle")?;
    linked_scan(&mut c, &target, 1800, 12, &mut edge, 40_000)?;
    linked_scan(&mut c, &target, 2048, 40, &mut edge, 40_000)?;
    verify_level(&c, 40, "linked tap")?;
    linked_send(&mut c, &target, 1, 0x44, &mut edge, 40_000)?;
    linked_scan(&mut c, &target, 2048, 1, &mut edge, 40_000)?;
    verify_level(&c, 41, "linked stock dial")?;
    if c.ram[REQUEST] != 41 || c.ram[0x6c] != 41 {
        return Err("target UI did not observe accepted radio level".into());
    }
    linked_scan(&mut c, &target, 1800, 12, &mut edge, 40_000)?;
    linked_scan(&mut c, &target, 2048, 40, &mut edge, 40_000)?;
    verify_level(&c, 0, "linked tap off")?;
    if c.ram[5] & 8 != 0 {
        return Err("linked off state left PA3 high".into());
    }
    linked_scan(&mut c, &target, 1800, 12, &mut edge, 40_000)?;
    linked_scan(&mut c, &target, 2048, 40, &mut edge, 40_000)?;
    verify_level(&c, 41, "linked tap recall")?;
    linked_send(&mut c, &target, 2, 0x49, &mut edge, 40_000)?;
    linked_scan(&mut c, &target, 2048, 1, &mut edge, 40_000)?;
    verify_level(&c, 40, "linked stock preset")?;
    linked_scan(&mut c, &target, 1800, 12, &mut edge, 40_000)?;
    linked_scan(&mut c, &target, 2048, 40, &mut edge, 40_000)?;
    verify_level(&c, 0, "linked tap before second stock preset")?;
    linked_send(&mut c, &target, 3, 0x49, &mut edge, 40_000)?;
    linked_scan(&mut c, &target, 2048, 1, &mut edge, 40_000)?;
    verify_level(&c, 60, "linked second stock preset")?;
    if c.ram[REQUEST] != 60 || c.ram[0x3f] != 2 {
        return Err("linked local output changed stock preset index or lost radio observation".into());
    }
    let mut expected_eeprom = [0xff; 128];
    expected_eeprom[..4].copy_from_slice(&ID);
    if c.board.eeprom != expected_eeprom {
        return Err("linked target changed synthetic EEPROM".into());
    }
    println!("Linked target: reset, tap 40, stock dial 41, tap off/recall 41, stock presets 40/60; caller context guarded, peak stack {}/5 at {:04X}", c.peak_depth, c.peak_site.unwrap_or_default());

    let mut fault = Cpu::linked();
    fault.board.eeprom[..4].copy_from_slice(&ID);
    until(&mut fault, &target, 1_000_000, |x| x.pc == MAIN)?;
    scan(&mut fault, &target, 2048, 48)?;
    if fault.ram[0x6f] & 1 == 0 || fault.ram[5] & 8 != 0 || fault.ram[0x26] | fault.ram[0x27] != 0 {
        return Err("target watchdog did not blank output and latch on missing edges".into());
    }
    fault.ram[12] |= 4;
    run_cycles(&mut fault, &target, 100_000)?;
    if fault.ram[0x6f] & 1 == 0 || fault.ram[5] & 8 != 0 || fault.ram[0x26] | fault.ram[0x27] != 0 {
        return Err("target output relit after a fault".into());
    }
    let mut lit_fault = c.clone();
    scan(&mut lit_fault, &target, 2048, 48)?;
    if lit_fault.ram[0x6f] & 1 == 0 || lit_fault.ram[5] & 8 != 0 || lit_fault.ram[0x26] | lit_fault.ram[0x27] != 0 {
        return Err("target watchdog did not blank a previously lit output".into());
    }
    let mut extra = Cpu::linked();
    extra.board.eeprom[..4].copy_from_slice(&ID);
    until(&mut extra, &target, 1_000_000, |x| x.pc == MAIN)?;
    extra.ram[12] |= 4;
    run_cycles(&mut extra, &target, 100)?;
    extra.ram[12] |= 4;
    run_cycles(&mut extra, &target, 100)?;
    if extra.ram[0x6f] & 1 == 0 || extra.ram[5] & 8 != 0 {
        return Err("target did not latch extra-edge fault".into());
    }
    println!("Linked target: missing edges blanked off and lit output; extra edge latched; later edge and timer did not relight");
    Ok(())
}

fn shared_start(c: &mut Cpu, stock: &[u16], draft: &[u16]) -> Result<(), String> {
    for event in [255, 0, 0, 0] {
        c.shared_event(stock, draft, event)?;
    }
    Ok(())
}

// The UI observes stock state, never modifies it, even during a pending gesture.
fn observe_stock(c: &mut Cpu, stock: &[u16], draft: &[u16]) -> Result<(), String> {
    let state = |cpu: &Cpu| {
        (
            cpu.ram[0x26],
            cpu.ram[0x27],
            cpu.ram[0x39],
            cpu.ram[0x3f],
            cpu.ram[LEVEL],
            cpu.board.eeprom,
            cpu.board.radio,
        )
    };
    let before = state(c);
    let actual = output(c);
    if c.shared_observe(stock, draft, actual)? != actual || state(c) != before {
        return Err("touch observation disagreed with or modified stock state".into());
    }
    Ok(())
}

fn remote_during_touch(baseline: &Cpu, stock: &[u16], draft: &[u16]) -> Result<(), String> {
    for (press, release) in [(10, 3), (10, 0), (75, 0)] {
        let mut c = baseline.clone();
        for _ in 0..press {
            c.shared_event(stock, draft, 1)?;
        }
        for _ in 0..release {
            c.shared_event(stock, draft, 0)?;
        }
        send(&mut c, stock, 5, 0x44, false)?;
        verify_level(&c, 41, "dial during touch")?;
        observe_stock(&mut c, stock, draft)?;
        if release == 0 {
            for _ in 0..60 {
                if c.shared_event(stock, draft, 1)? != 41 {
                    return Err("held contact overrode dial".into());
                }
            }
        }
        for _ in 0..45 {
            if c.shared_event(stock, draft, 0)? != 41 {
                return Err("stale tap overrode dial".into());
            }
        }
    }
    println!("Stock dial superseded pending tap, pressed finger and active hold");
    Ok(())
}

// Both routines share the clock and stack; only the stock code owns the output.
// One scan per draft tick is a test fixture, not a measured wall clock.
fn touch_shadow(mut c: Cpu, stock: &[u16], draft: &[u16]) -> Result<(), String> {
    shared_start(&mut c, stock, draft)?;
    let trials = c.stress_context(stock, draft)?;
    println!(
        "Shared stack: {trials} interrupt placements across four banks for observation, tap, presets and holds"
    );
    observe_stock(&mut c, stock, draft)?;
    remote_during_touch(&c, stock, draft)?;
    let mut samples = |count: u64, raw: u16, never_off: bool| -> Result<u8, String> {
        let mut level = c.ram[REQUEST];
        for _ in 0..count {
            scan(&mut c, stock, raw, 1)?;
            let touched = u8::from(c.ram[0x3c] & 15 == 1);
            level = c.shared_event(stock, draft, touched)?;
            if never_off && level == 0 {
                return Err("unexpected dark sample during gesture".into());
            }
        }
        Ok(level)
    };
    for (touch, idle, expected) in [(15, 15, 40), (15, 15, 40), (15, 320, 60)] {
        samples(touch, 1800, true)?;
        if samples(idle, 2048, true)? != expected {
            return Err("filtered double tap or preset timeout mismatch".into());
        }
    }
    samples(15, 1800, true)?;
    if samples(48, 2048, false)? != 0 {
        return Err("single tap failed to turn off".into());
    }
    samples(15, 1800, false)?;
    if samples(48, 2048, false)? != 60 {
        return Err("tap failed to restore brightness".into());
    }
    samples(75, 1800, true)?;
    let raised = samples(48, 2048, true)?;
    samples(75, 1800, true)?;
    let lowered = samples(48, 2048, true)?;
    if raised <= 60 || lowered >= raised {
        return Err("filtered hold direction mismatch".into());
    }
    let base = output(&c);
    send(&mut c, stock, 5, 0x44, false)?;
    verify_level(&c, (base + 1).min(90), "stock dial in touch fixture")?;
    observe_stock(&mut c, stock, draft)?;
    println!(
        "Stock touch filter -> draft: double tap without blackout, preset 60, off, restored 60, holds {raised} then {lowered}"
    );
    Ok(())
}

fn run_cycles(c: &mut Cpu, stock: &[u16], n: u64) -> Result<(), String> {
    let stop = c.cycles + n;
    until(c, stock, n + 4, |cpu| cpu.cycles >= stop)
}

// Simulated fault observations are not acceptance criteria for real hardware.
fn stock_diagnostics(boot: &Cpu, stock: &[u16]) -> Result<(), String> {
    let mut c = boot.clone();
    verify_level(&c, 0, "off fault fixture")?;
    let initial = c.board.rises;
    for _ in 0..4 {
        c.ram[12] |= 4;
        run_cycles(&mut c, stock, 66_666)?;
    }
    let regular = c.board.rises - initial;
    let before = c.board.rises;
    run_cycles(&mut c, stock, 300_000)?;
    println!(
        "Stock off diagnostic: {regular} PA3 rises with periodic edges; {} after edges stopped; final virtual PA3={}",
        c.board.rises - before,
        (c.ram[5] >> 3) & 1
    );
    verify_level(&c, 0, "off after missing edges")?;

    let mut c = boot.clone();
    scan(&mut c, stock, 2048, 32)?;
    let mut first_contact = None;
    let mut release = None;
    let start = c.cycles;
    for n in 1..=480 {
        scan(&mut c, stock, 1800, 1)?;
        if c.ram[0x3c] & 15 == 1 {
            first_contact.get_or_insert(n);
        } else if first_contact.is_some() && release.is_none() {
            release = Some(n);
        }
    }
    println!(
        "Stock 480-scan constant touch: contact {first_contact:?}, first filtered release {release:?}, average {} CPU cycles/scan",
        (c.cycles - start) / 480
    );
    if first_contact.is_none() {
        return Err("touch fixture never recognized contact".into());
    }

    let mut c = boot.clone();
    send(&mut c, stock, 1, 0x49, false)?;
    verify_level(&c, 40, "stalled sensor fixture")?;
    c.board.stalled_touch = true;
    until(&mut c, stock, 100_000, |x| x.ram[0x195] & 0x40 != 0)?;
    c.board
        .enqueue(&[0xdd, ID[0], ID[1], ID[2], ID[3], 2, 0x49, 0], false)?;
    let start = c.interrupts;
    run_cycles(&mut c, stock, 300_000)?;
    println!(
        "Stock stalled touch: {} IRQs, FIFO pending={}, level {}, PC {:04X}",
        c.interrupts - start,
        c.board.radio[97] & 0x40 != 0,
        output(&c),
        c.pc
    );
    Ok(())
}

fn ram_scenarios(stock: &[u16], main: &Cpu) -> Result<(), String> {
    // Isolated first-use EEPROM fixture. No live reader, board or real identifiers.
    let mut first = Cpu::receiver();
    until(&mut first, stock, 1_000_000, |x| x.pc == MAIN)?;
    first
        .board
        .enqueue(&[0xee, ID[0], ID[1], ID[2], ID[3], 1, 0, 0], false)?;
    until(&mut first, stock, 12_000_000, |x| {
        x.pc == MAIN && x.board.packets == 1
    })?;
    if first.board.eeprom[..4] != ID {
        return Err("synthetic EEPROM fixture was not initialized".into());
    }
    // Deliberately straddle an 8-bit boundary in the filtered touch baseline.
    let mut drift = main.clone();
    for value in [2040, 2056, 2050, 2045, 2040, 2056] {
        scan(&mut drift, stock, value, 180)?;
    }
    let mut missing = Vec::new();
    let mut count = 0;
    for (pc, &word) in stock.iter().enumerate() {
        if crate::cpu::operand(word) != Some(0) {
            continue;
        }
        count += 1;
        if ![main, &first, &drift].iter().any(|c| c.indirect_sites[pc]) {
            missing.push(format!("{pc:04X}"));
        }
    }
    println!(
        "Indirect RAM sites across main, EEPROM and drift fixtures: {}/{count}; missing: {missing:?}",
        count - missing.len()
    );
    if !missing.is_empty()
        || main.channel_indices | first.channel_indices | drift.channel_indices != 7
    {
        return Err("indirect or channel index coverage incomplete".into());
    }
    println!(
        "Observed channel-index mask {:03b}; peak receiver depth {}/5",
        main.channel_indices | first.channel_indices | drift.channel_indices,
        main.peak_depth.max(first.peak_depth).max(drift.peak_depth)
    );
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Stimulus {
    Normal,
    Missing,
    Extra,
    Stall,
}

// A PC-only logical lamp, not a GPIO or phase driver. The host can blank it
// even when the simulated receiver never returns to its foreground loop.
#[derive(Clone)]
struct Fixture {
    cpu: Cpu,
    deadline: u64,
    tick_cycles: u64,
    interval: u64,
    next_edge: u64,
    last_edge: Option<u64>,
    level: u8,
    tripped: bool,
    fault_pending: bool,
    max_lag: u64,
}

impl Fixture {
    fn tick(
        &mut self,
        stock: &[u16],
        draft: &[u16],
        raw: u16,
        stimulus: Stimulus,
    ) -> Result<u8, String> {
        self.cpu.board.touch_count = raw;
        self.cpu.board.stalled_touch = stimulus == Stimulus::Stall;
        let scans = self.cpu.board.scans;
        let mut healthy = true;
        let mut extra = None;
        let tolerance = self.interval / 20;
        self.deadline += self.tick_cycles;
        while self.cpu.cycles < self.deadline {
            let now = self.cpu.cycles;
            let mut edge = false;
            if now >= self.next_edge {
                self.next_edge += self.interval;
                edge = stimulus != Stimulus::Missing;
                if stimulus == Stimulus::Extra {
                    extra = Some(now + 32);
                }
            }
            if extra.is_some_and(|time| now >= time) {
                extra = None;
                edge = true;
            }
            if edge {
                if let Some(previous) = self.last_edge {
                    healthy &= (now - previous).abs_diff(self.interval) <= tolerance;
                }
                self.last_edge = Some(now);
                self.cpu.ram[12] |= 4;
            }
            self.cpu.step(stock)?;
        }
        healthy &= self
            .last_edge
            .is_some_and(|t| self.cpu.cycles - t <= self.interval + tolerance);
        // One modeled TMR0 service interval is the scheduling budget. A radio
        // transfer may still be in progress at the sampling boundary.
        let cutoff = self.deadline + 124 * 64;
        let fresh = self.cpu.board.scans > scans;
        while fresh && self.cpu.pc != MAIN && self.cpu.cycles < cutoff {
            self.cpu.step(stock)?;
        }
        let ready = fresh && self.cpu.pc == MAIN && self.cpu.cycles <= cutoff;
        self.max_lag = self.max_lag.max(self.cpu.cycles - self.deadline);
        if !self.tripped && (!healthy || !ready) {
            self.tripped = true;
            self.fault_pending = true;
            self.level = 0;
        }
        if ready {
            let event = if self.fault_pending {
                0xf0
            } else {
                u8::from(self.cpu.ram[0x3c] & 15 == 1)
            };
            let request = self.cpu.shared_event(stock, draft, event)?;
            self.fault_pending = false;
            if request > 90 || (self.tripped && request != 0) {
                return Err(format!("invalid draft output request {request}"));
            }
            self.level = request;
        }
        Ok(self.level)
    }

    fn hold(&mut self, stock: &[u16], draft: &[u16], raw: u16, ticks: usize) -> Result<u8, String> {
        for _ in 0..ticks {
            self.tick(stock, draft, raw, Stimulus::Normal)?;
            if self.tripped {
                return Err(format!(
                    "unexpected virtual trip at cycle {}, PC {:04X}, foreground lag {}, scans {}",
                    self.cpu.cycles,
                    self.cpu.pc,
                    self.cpu.cycles - self.deadline,
                    self.cpu.board.scans
                ));
            }
        }
        Ok(self.level)
    }
}

fn virtual_load(boot: &Cpu, stock: &[u16], draft: &[u16]) -> Result<(), String> {
    for (tick_cycles, hz) in [(40_000, 50), (40_000, 60), (80_000, 50), (80_000, 60)] {
        let mut cpu = boot.clone();
        scan(&mut cpu, stock, 2048, 32)?;
        shared_start(&mut cpu, stock, draft)?;
        let interval = tick_cycles * 100 / (2 * hz);
        let mut f = Fixture {
            deadline: cpu.cycles,
            interval,
            next_edge: cpu.cycles + interval / 2,
            last_edge: None,
            cpu,
            tick_cycles,
            level: 0,
            tripped: false,
            fault_pending: false,
            max_lag: 0,
        };
        f.hold(stock, draft, 2048, 5)?;
        let off = f.clone();
        // A long physical contact may be truncated by the factory filter.
        // Report what the UI actually receives, not just ideal input tests.
        let mut long = off.clone();
        let mut first_release = None;
        let mut contact_seen = false;
        for t in 1..=450 {
            long.hold(stock, draft, 1800, 1)?;
            if long.cpu.ram[0x3c] & 15 == 1 {
                contact_seen = true;
            } else if contact_seen && first_release.is_none() {
                first_release = Some(t);
            }
        }
        if !contact_seen {
            return Err("no contact in full-length hold".into());
        }
        println!(
            "Filtered 450-tick hold from off: {tick_cycles} cycles/tick, {hz} Hz, level {}, first early release {first_release:?}",
            long.level
        );
        f.hold(stock, draft, 1800, 12)?;
        if f.hold(stock, draft, 2048, 40)? != 40 {
            return Err("timed tap did not restore level 40".into());
        }
        let lit = f.clone();
        f.hold(stock, draft, 1800, 12)?;
        f.hold(stock, draft, 2048, 10)?;
        f.hold(stock, draft, 1800, 12)?;
        f.hold(stock, draft, 2048, 10)?;
        f.hold(stock, draft, 1800, 12)?;
        if f.hold(stock, draft, 2048, 310)? != 60 {
            return Err("timed preset sequence failed".into());
        }
        f.hold(stock, draft, 1800, 75)?;
        let up = f.hold(stock, draft, 2048, 40)?;
        f.hold(stock, draft, 1800, 75)?;
        let down = f.hold(stock, draft, 2048, 40)?;
        if up <= 60 || down >= up {
            return Err("timed ramp did not reverse".into());
        }
        f.hold(stock, draft, 1800, 12)?;
        if f.hold(stock, draft, 2048, 40)? != 0 {
            return Err("timed off request failed".into());
        }
        for initial in [&off, &lit] {
            for fault in [Stimulus::Missing, Stimulus::Extra, Stimulus::Stall] {
                let mut trial = initial.clone();
                for _ in 0..6 {
                    if trial.tick(stock, draft, 2048, fault)? != 0 || !trial.tripped {
                        return Err("fault did not blank virtual lamp".into());
                    }
                }
                for _ in 0..10 {
                    if trial.tick(stock, draft, 2048, Stimulus::Normal)? != 0 {
                        return Err("virtual lamp relit after fault".into());
                    }
                }
                if trial.fault_pending || trial.cpu.shared_observe(stock, draft, 40)? != 0 {
                    return Err("draft failed to latch the fault".into());
                }
            }
        }
        println!(
            "Virtual lamp ({tick_cycles} cycles/tick, {hz} Hz): tap 40, preset 60, holds {up}/{down}, off; 6 fault cases latched off, max foreground lag {} cycles",
            f.max_lag
        );
    }
    Ok(())
}

pub fn check(stock: &[u16], draft: &[u16]) -> Result<(), String> {
    compare_presets(stock, draft)?;
    let mut c = Cpu::receiver();
    c.board.eeprom[..4].copy_from_slice(&ID);
    until(&mut c, stock, 1_000_000, |x| x.pc == MAIN)?;
    println!(
        "Reset reached main loop at {:04X} after {} model cycles",
        c.pc, c.cycles
    );
    verify_level(&c, 0, "startup")?;
    stock_diagnostics(&c, stock)?;
    virtual_load(&c, stock, draft)?;
    startup_checks(&c, stock, draft)?;
    packet(&mut c, stock, 1, 0x49, false, 40)?;
    packet(&mut c, stock, 1, 0x49, false, 40)?;
    packet(&mut c, stock, 2, 0x44, true, 40)?;
    packet(&mut c, stock, 3, 0x44, false, 41)?;
    packet(&mut c, stock, 4, 0x45, false, 40)?;
    let rises = c.board.rises;
    let overflows = c.board.timer_irqs;
    c.ram[12] |= 4;
    until(&mut c, stock, 100_000, |x| {
        x.pc == MAIN && x.board.rises > rises
    })?;
    if c.board.timer_irqs != overflows + 1 {
        return Err("unexpected timer overflow count".into());
    }
    println!("Synthetic edge -> timer overflow -> virtual output transition");
    scan(&mut c, stock, 2048, 32)?;
    verify_level(&c, 40, "idle")?;
    touch_shadow(c.clone(), stock, draft)?;
    for (before, after) in [(40, 60), (60, 90), (90, 0), (0, 40)] {
        scan(&mut c, stock, 1800, 32)?;
        verify_level(&c, before, "contact")?;
        if c.ram[0x3c] & 15 != 1 {
            return Err("synthetic touch not recognized".into());
        }
        scan(&mut c, stock, 2048, 16)?;
        verify_level(&c, after, "release")?;
        if c.ram[0x3c] & 15 != 0 {
            return Err("synthetic release not recognized".into());
        }
        println!("Touch: held at {before}, released to {after}");
    }
    dial_sweep(&mut c, stock, draft)?;
    if let Some((lo, hi)) = c.indirect_range {
        println!("Primary run indirect RAM range {lo:02X}..{hi:02X}");
    }
    ram_scenarios(stock, &c)?;
    println!(
        "Guarded receiver: {} indirect sites reached, peak return depth {}/5",
        c.indirect_sites.iter().filter(|&&v| v).count(),
        c.peak_depth
    );
    println!(
        "Executed {} distinct word addresses, {} interrupts, {} conversions",
        c.seen.iter().filter(|&&x| x).count(),
        c.interrupts,
        c.board.scans
    );
    Ok(())
}

fn transfer(
    tx: &mut Cpu,
    remote: &[u16],
    rx: &mut Cpu,
    stock: &[u16],
    command: u8,
    level: u8,
    draft: &[u16],
) -> Result<(), String> {
    let previous = tx.board.tx_frames;
    let mut last = previous;
    let mut first = Vec::new();
    while last < previous + 10 {
        until(tx, remote, 500_000, |x| x.board.tx_frames != last)?;
        last = tx.board.tx_frames;
        let frame = &tx.board.tx_fifo;
        if frame.len() != 9 || frame[0] != 8 || frame[1] != 0xdd || frame[7] != command {
            return Err(format!(
                "unexpected virtual transmission; expected command {command:02X}"
            ));
        }
        if first.is_empty() {
            first = frame.clone();
        }
        if *frame != first {
            return Err("event changed during transmit burst".into());
        }
        let received = rx.board.packets;
        let prior_sequence = rx.ram[0x39];
        rx.board.enqueue(&frame[1..], false)?;
        until(rx, stock, 100_000, |x| {
            x.pc == MAIN && x.board.radio[97] & 0x40 == 0
        })?;
        if rx.board.packets != received + 1 {
            return Err("receiver did not drain the virtual FIFO".into());
        }
        verify_level(rx, level, "virtual link")?;
        let accepted = rx.ram[0x39] != prior_sequence;
        if accepted != (last == previous + 1) {
            return Err("unexpected stock repeat behavior".into());
        }
        if accepted {
            observe_stock(rx, stock, draft)?;
        }
        if rx.ram[REQUEST] != level {
            return Err(format!("touch UI out of sync on virtual frame {last}"));
        }
    }
    println!("Remote {command:02X}: ten identical FIFO payloads -> receiver level {level}");
    Ok(())
}

fn paired_machines(remote: &[u16], mut rx: Cpu) -> Result<(Cpu, Cpu), String> {
    if remote.len() != 2048 || remote[0] != 0x180a || remote[9] != 0x1eb8 || remote[10] != 0x1e2d {
        return Err("not the expected MC003S remote layout".into());
    }
    let mut tx = Cpu::machine();
    // Pretend the receiver was already paired; no real device or identifier output.
    for (dst, word) in rx.board.eeprom[..3].iter_mut().zip(&remote[16..19]) {
        if word >> 8 != 0x3c {
            return Err("unexpected remote constant table".into());
        }
        *dst = *word as u8;
    }
    rx.board.eeprom[3] = 0;
    tx.input_b(0x68);
    until(&mut tx, remote, 30_000_000, |x| x.asleep())?;
    if tx.board.tx_frames != 0 {
        return Err("transmission before input".into());
    }
    Ok((tx, rx))
}

pub fn pair(remote: &[u16], stock: &[u16], draft: &[u16]) -> Result<(), String> {
    layout(stock, draft)?;
    let (mut tx, mut rx) = paired_machines(remote, Cpu::receiver())?;
    until(&mut rx, stock, 1_000_000, |x| x.pc == MAIN)?;
    shared_start(&mut rx, stock, draft)?;
    tx.input_b(0x60);
    until(&mut tx, remote, 500_000, |x| {
        x.pc == 0x7a3 && x.ram[0x7a] >= 2
    })?;
    tx.input_b(0x68);
    transfer(&mut tx, remote, &mut rx, stock, 0x49, 40, draft)?;
    for (pins, command, level) in [([0x48, 0x08], 0x44, 41), ([0x48, 0x68], 0x45, 40)] {
        for pattern in pins {
            tx.input_b(pattern);
            let state = ((pattern >> 6) & 1) | ((pattern >> 4) & 2);
            until(&mut tx, remote, 200_000, |x| x.ram[0x2b] == state)?;
        }
        transfer(&mut tx, remote, &mut rx, stock, command, level, draft)?;
    }
    until(&mut tx, remote, 30_000_000, |x| x.asleep())?;
    if tx.board.tx_frames != 30 || rx.board.packets != 30 {
        return Err("unexpected virtual packet count".into());
    }
    println!(
        "Remote slept, woke on GPIO, sent 3 bursts, and slept again. FIFO-only link; no RF or pairing exchange."
    );
    // Inspect only the virtual handheld. Do not forward hold events to the receiver.
    tx.input_b(0x60);
    until(&mut tx, remote, 12_000_000, |x| x.board.tx_frames > 30)?;
    let held = tx.board.tx_fifo.clone();
    if held.len() != 9 || held[1] != 0xee {
        return Err("expected a sustained-press event".into());
    }
    until(&mut tx, remote, 1_000_000, |x| {
        x.pc == 0x7a3 && x.ram[0x7a] >= 3
    })?;
    tx.input_b(0x68);
    until(&mut tx, remote, 1_000_000, |x| {
        x.board.tx_fifo.len() == 9 && x.board.tx_fifo[6] != held[6] && x.pc == 0x7a3
    })?;
    if tx.board.tx_fifo[1] != 0xdd || tx.board.tx_fifo[7] != 0x49 {
        return Err("unexpected post-hold event in stock remote".into());
    }
    println!(
        "Handheld: sustained event {:02X}; on release next event {:02X}/{:02X}",
        held[1], tx.board.tx_fifo[1], tx.board.tx_fifo[7]
    );
    Ok(())
}

// One complete short-press burst from the handheld ROM, in nominal U8
// cycles (4 MHz TX to 8 MHz RX). Keep identity bytes in memory only.
fn short_burst(remote: &[u16], mut tx: Cpu) -> Result<Vec<(u64, u8, [u8; 8])>, String> {
    tx.input_b(0x60);
    run_cycles(&mut tx, remote, 90 * 4000)?;
    tx.input_b(0x68);
    let first = tx.cycles;
    let mut burst = Vec::new();
    for n in 1..=10 {
        until(&mut tx, remote, 500_000, |x| x.board.tx_frames == n)?;
        let fifo = &tx.board.tx_fifo;
        if fifo.len() != 9 || fifo[0] != 8 || fifo[1] != 0xdd || fifo[7] != 0x49 {
            return Err("invalid handheld short-press burst".into());
        }
        let mut frame = [0; 8];
        frame.copy_from_slice(&fifo[1..]);
        burst.push(((tx.cycles - first) * 2, tx.board.radio[15] & 127, frame));
    }
    if burst.iter().any(|(_, channel, frame)| *channel != 0x26 || *frame != burst[0].2) {
        return Err("handheld changed channel or payload within short burst".into());
    }
    Ok(burst)
}

pub fn radio_burst_image(remote: &[u16], stock: &[u16], image: &[u16]) -> Result<(), String> {
    if image != crate::full::build(stock, 8_000_000)?.as_slice() {
        return Err("saved radio candidate does not match its stock/8M build".into());
    }
    let (tx, paired) = paired_machines(remote, Cpu::receiver())?;
    let burst = short_burst(remote, tx)?;
    for (name, p, candidate) in [("stock", stock, false), ("candidate", image, true)] {
        for (period, latency) in [(66_667, 6000), (80_000, 8192)] {
            let mut base = if candidate { Cpu::full() } else { Cpu::receiver() };
            base.board.eeprom = paired.board.eeprom;
            base.board.touch_latency = latency;
            let mut edge = Some(period / 8);
            full_run(&mut base, p, 500, 8_000_000, 2048, &mut edge, period)?;
            for lit in [false, true] {
                if lit {
                    full_run(&mut base, p, 90, 8_000_000, 1818, &mut edge, period)?;
                    full_run(&mut base, p, 550, 8_000_000, 2048, &mut edge, period)?;
                }
                verify_level(&base, if lit { 40 } else { 0 }, "burst starting state")?;
                for phase in 0..64 {
                    let mut c = base.clone();
                    let mut next = edge.unwrap();
                    // 64 starts spaced 0.75 ms apart cover a full three-slot scan.
                    let origin = c.cycles + phase * 6000 + 8000;
                    let mut stable = 0;
                    let mut commits = 0;
                    for &(offset, channel, frame) in &burst {
                        let end = origin + offset + 6400;
                        while c.cycles < end {
                            if c.cycles >= next {
                                c.ram[12] |= 4;
                                next += period;
                            }
                            let pc = c.pc;
                            let cycle = c.cycles;
                            c.step(p)?;
                            if pc == 0x18b && c.pc == 0x18c { commits += 1; }
                            if c.board.radio[15] == (0x80 | channel) && c.ram[5] & 1 != 0
                                && c.ram[0x85] & 1 == 0 && c.board.radio[97] & 64 == 0
                            {
                                stable += c.cycles - cycle;
                            } else {
                                stable = 0;
                            }
                        }
                        // 1 ms of settling plus 0.8 ms for a frame are fixtures.
                        if stable >= 8000 + 6400 {
                            c.board.enqueue(&frame, false)?;
                            c.board.radio[15] &= 0x7f;
                            stable = 0;
                        }
                    }
                    let end = c.cycles + 100 * 8000;
                    while c.cycles < end {
                        if c.cycles >= next {
                            c.ram[12] |= 4;
                            next += period;
                        }
                        let pc = c.pc;
                        c.step(p)?;
                        if pc == 0x18b && c.pc == 0x18c { commits += 1; }
                    }
                    let target = match (lit, candidate) { (false, _) => 40, (true, false) => 60, (true, true) => 0 };
                    let before = c.board.rises;
                    full_run(&mut c, p, 40, 8_000_000, 2048, &mut Some(next), period)?;
                    if commits != 1 || c.ram[0x39] != burst[0].2[5] || (c.board.rises != before) != (target != 0)
                        || c.board.eeprom != base.board.eeprom || (candidate && c.ram[REQUEST] != target)
                    {
                        return Err(format!("{name} {period}/{latency} lit={lit} phase {phase}: {commits} commits, {} reads, {} rises",
                            c.board.packets, c.board.rises - before));
                    }
                    verify_level(&c, target, "gated handheld burst")?;
                }
                println!("{name} {period}/{latency} lit={lit}: 64/64 tuned handheld bursts committed once with expected output");
            }
        }
    }
    Ok(())
}
