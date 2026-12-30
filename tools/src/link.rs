use crate::{asm, cpu};

const INIT: usize = 0x3d2;
const MAIN: usize = 0x3e2;
const EDGE: usize = 0x2b3;
const OUTPUT: usize = 0x2c2;
const TIMER: usize = 0x2c7;
const HOOK: usize = 0x680;
const UI: usize = 0x720;

fn operand(word: u16) -> Option<usize> {
    cpu::operand(word)
}

fn target(word: u16) -> Option<usize> {
    (0x1000..0x2000).contains(&word).then_some(usize::from(word & 2047))
}

pub fn build(stock: &[u16], hook: &str, gestures: &str) -> Result<Vec<u16>, String> {
    if stock.len() != 2048 || stock[0] != 0x180a || stock[9] != 0x1a96 || stock[10] != 0x1d92 {
        return Err("not the reviewed receiver layout".into());
    }
    for (at, expected) in [
        (INIT, 0x01bc), (MAIN, 0x133f), (EDGE, 0x3240),
        (OUTPUT, 0x2985), (TIMER, 0x3284),
        (0x194, 0x3264), (0x2b4, 0x2d0c),
        (0x2c3, 0x2d8b), (0x2c8, 0x2c0c),
    ] {
        if stock[at] != expected {
            return Err(format!("receiver hook contract mismatch at {at:04X}"));
        }
    }
    let (wrapper, labels) = asm::symbols(hook, HOOK as u16)?;
    let ui = asm::assemble_at(gestures, UI as u16)?;
    if wrapper.len() > UI - HOOK || ui.len() > 2048 - UI {
        return Err("target hook or UI exceeds reserved ROM".into());
    }
    for name in ["init", "main"] {
        let label = labels.get(name).copied().ok_or_else(|| format!("missing {name}"))?;
        if label < HOOK as u16 || label >= UI as u16 || (name == "init" && label as usize != HOOK) {
            return Err(format!("invalid {name} entry point"));
        }
    }
    for name in ["edge", "output", "timer"] {
        if !labels.get(name).is_some_and(|&x| (HOOK as u16..UI as u16).contains(&x)) {
            return Err(format!("invalid {name} entry point"));
        }
    }
    let end = UI + ui.len();
    if stock[HOOK..].iter().any(|&x| x != 0) {
        return Err("reserved target ROM overlaps nonzero receiver words".into());
    }
    for (pc, &word) in stock.iter().enumerate() {
        if target(word).is_some_and(|dst| dst >= HOOK) {
            return Err(format!("receiver branches into reserved ROM at {pc:04X}"));
        }
        if operand(word).is_some_and(|f| (0x61..=0x6f).contains(&f) || matches!(f, 0x7c | 0x7d)) {
            return Err(format!("receiver directly references reserved RAM at {pc:04X}"));
        }
    }
    for (pc, &word) in ui.iter().enumerate() {
        if let Some(dst) = target(word) {
            if dst < UI || dst >= end {
                return Err(format!("UI branch at {:04X} leaves its target window", UI + pc));
            }
        }
        if let Some(f) = operand(word) {
            if !(0x61..=0x6b).contains(&f) && !(f == 3 && (0x2000..0x2800).contains(&word)) {
                return Err(format!("UI references unreserved RAM at {:04X}", UI + pc));
            }
        }
    }
    for (pc, &word) in wrapper.iter().enumerate() {
        if let Some(dst) = target(word) {
            if !(HOOK..HOOK + wrapper.len()).contains(&dst) && dst != UI && !matches!(dst, 0x194 | 0x2b4 | 0x2c3 | 0x2c8 | 0x3d3 | 0x3e3) {
                return Err(format!("hook branch at {:04X} targets an unapproved address", HOOK + pc));
            }
        }
        if let Some(f) = operand(word) {
            if !matches!(f, 3 | 5 | 0x26 | 0x27 | 0x39 | 0x3c | 0x40 | 0x61..=0x6f | 0x7c | 0x7d) {
                return Err(format!("hook references unreserved RAM at {:04X}", HOOK + pc));
            }
        }
    }
    let mut linked = stock.to_vec();
    for (at, name) in [
        (INIT, "init"), (MAIN, "main"), (EDGE, "edge"),
        (OUTPUT, "output"), (TIMER, "timer"),
    ] {
        linked[at] = 0x1800 | labels[name];
    }
    linked[HOOK..HOOK + wrapper.len()].copy_from_slice(&wrapper);
    linked[UI..end].copy_from_slice(&ui);
    Ok(linked)
}

pub fn sources() -> Result<(String, String), String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |name| std::fs::read_to_string(root.join(name)).map_err(|e| e.to_string());
    Ok((read("hook.asm")?, read("gestures.asm")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stock() -> Vec<u16> {
        let mut stock = vec![0; 2048];
        for (at, word) in [(0, 0x180a), (9, 0x1a96), (10, 0x1d92), (INIT, 0x1bc),
            (MAIN, 0x133f), (EDGE, 0x3240), (OUTPUT, 0x2985), (TIMER, 0x3284),
            (0x194, 0x3264), (0x2b4, 0x2d0c), (0x2c3, 0x2d8b), (0x2c8, 0x2c0c)] {
            stock[at] = word;
        }
        stock
    }

    #[test]
    fn target_link_is_deterministic_and_preserves_stock_except_hooks() {
        let (hook, ui) = sources().unwrap();
        let stock = stock();
        let a = build(&stock, &hook, &ui).unwrap();
        assert_eq!(a, build(&stock, &hook, &ui).unwrap());
        let labels = asm::symbols(&hook, HOOK as u16).unwrap().1;
        assert_eq!(a[INIT], 0x1800 | labels["init"]);
        assert_eq!(a[MAIN], 0x1800 | labels["main"]);
        assert_eq!(a[EDGE], 0x1800 | labels["edge"]);
        assert_eq!(a[OUTPUT], 0x1800 | labels["output"]);
        assert_eq!(a[TIMER], 0x1800 | labels["timer"]);
        for (i, (&before, &after)) in stock.iter().zip(&a).enumerate() {
            if i < HOOK && ![INIT, MAIN, EDGE, OUTPUT, TIMER].contains(&i) {
                assert_eq!(before, after);
            }
        }
    }

    #[test]
    fn rejects_overlap_bad_hooks_and_unreserved_ram() {
        let (hook, ui) = sources().unwrap();
        let mut stock = stock();
        stock[INIT] = 0;
        assert!(build(&stock, &hook, &ui).is_err());
        stock[INIT] = 0x1bc;
        stock[0x7ff] = 0x7c;
        assert!(build(&stock, &hook, &ui).is_err());
        stock[0x7ff] = 0;
        stock[0x100] = 0x1fff;
        assert!(build(&stock, &hook, &ui).is_err());
        stock[0x100] = 0x00fc;
        assert!(build(&stock, &hook, &ui).is_err());
    }
}
