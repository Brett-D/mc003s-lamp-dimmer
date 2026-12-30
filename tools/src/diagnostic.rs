use crate::{asm, cpu};
use std::collections::{BTreeMap, BTreeSet};

const BOOT: usize = 0x3cc;
const POLL: usize = 0x232;
const HOOK: usize = 0x660;
const UI: usize = 0x720;

fn branch(word: u16) -> Option<usize> {
    (0x1000..0x2000).contains(&word).then_some(usize::from(word & 2047))
}

fn forbidden(word: u16) -> bool {
    matches!(word, 0x2b8b | 0x12f0 | 0x1488 | 0x1554 | 0x1608 | 0x15e6 | 0x164d | 0x1194 | 0x11ba | 0x11b3)
}

fn forbidden_target(dst: usize) -> bool {
    matches!(dst, 0x2f0 | 0x488 | 0x554 | 0x608 | 0x5e6 | 0x64d | 0x194 | 0x1ba | 0x1b3)
}

fn allowed(pc: usize) -> bool {
    matches!(pc, 0 | 0x0a | 0x3cc)
        || (0x00b..=0x150).contains(&pc)
        || (0x1f5..=0x295).contains(&pc)
        || (0x462..=0x487).contains(&pc)
        || (0x582..=0x5a0).contains(&pc)
        || (0x5b0..=0x5bd).contains(&pc)
        || (0x626..=0x62d).contains(&pc)
        || (HOOK..=0x7ff).contains(&pc)
}

fn writes(word: u16, file: usize) -> bool {
    if word & 127 != file as u16 {
        return false;
    }
    (0x80..=0xff).contains(&word)
        || (0x180..=0xfff).contains(&word) && (word & 128 != 0 || word >> 8 == 1)
        || (0x2800..=0x2fff).contains(&word)
}

fn banks_after(word: u16, banks: u8) -> u8 {
    if (0x2800..=0x2fff).contains(&word) && word & 127 == 3 {
        let bit = (word >> 7) & 7;
        if matches!(bit, 5 | 6) {
            let mask = 1u8 << (bit - 5);
            let set = word < 0x2c00;
            let mut next = 0u8;
            for bank in 0u8..4 {
                if banks & (1 << bank) != 0 {
                    let value = if set { bank | mask } else { bank & !mask };
                    next |= 1 << value;
                }
            }
            return next;
        }
    }
    if word == 0x0183 {
        return 1;
    }
    if writes(word, 3) {
        return 0x0f;
    }
    banks
}

fn unsafe_port(word: u16, banks: u8) -> Option<&'static str> {
    if word & 127 != 5 || !writes(word, 5) {
        return None;
    }
    let port = banks & 0b0101 != 0;
    let tris = banks & 0b1010 != 0;
    if (0x2800..=0x2fff).contains(&word) {
        let bit = (word >> 7) & 7;
        let set = word < 0x2c00;
        if bit == 3 && ((port && set) || (tris && !set)) {
            return Some("PA3 activation or output-direction enable");
        }
        if bit == 4 && ((port && !set) || (tris && set)) {
            return Some("radio select assertion or input-direction enable");
        }
        return None;
    }
    if word == 0x0185 {
        if tris {
            return Some("TRISA clear enables PA3 output");
        }
        if port {
            return Some("PORTA clear asserts radio select");
        }
        return None;
    }
    Some("unknown PORTA/TRISA write could activate PA3 or radio select")
}

fn reachable(image: &[u16], start: usize) -> Result<BTreeSet<usize>, String> {
    let mut seen = BTreeSet::new();
    let mut states = BTreeSet::new();
    let mut todo = vec![(start, 1u8)];
    while let Some((pc, banks)) = todo.pop() {
        if !states.insert((pc, banks)) {
            continue;
        }
        if !allowed(pc) {
            return Err(format!("diagnostic control flow escapes to {pc:04X}"));
        }
        let word = *image.get(pc).ok_or_else(|| format!("diagnostic PC outside ROM: {pc:04X}"))?;
        if pc >= HOOK && word == 0 {
            return Err(format!("diagnostic control flow reaches empty reserved ROM at {pc:04X}"));
        }
        if forbidden(word) {
            return Err(format!("diagnostic reaches forbidden output/radio/EEPROM instruction at {pc:04X}"));
        }
        if pc >= HOOK && word == 0x7e {
            return Err(format!("diagnostic RETFIE could enable interrupts at {pc:04X}"));
        }
        if writes(word, 2) {
            return Err(format!("diagnostic reaches computed PCL write at {pc:04X}"));
        }
        if pc >= HOOK && writes(word, 10) {
            return Err(format!("diagnostic writes PCLATH at {pc:04X}"));
        }
        if let Some(reason) = unsafe_port(word, banks) {
            return Err(format!("diagnostic {reason} at {pc:04X}, possible banks {banks:04b}"));
        }
        if writes(word, 0x0b) && word != 0x018b && !(0x2c00..=0x2fff).contains(&word) {
            return Err(format!("diagnostic enables interrupts at {pc:04X}"));
        }
        if writes(word, 0x12) && banks & 1 != 0 && word != 0x2f92 && !(0x2c00..=0x2fff).contains(&word) {
            return Err(format!("diagnostic could enable TC0 at {pc:04X}"));
        }
        if writes(word, 0x10) && banks & 0b0100 != 0 {
            return Err(format!("diagnostic could write EEPROM control at {pc:04X}"));
        }
        seen.insert(pc);
        if word == 0x7c || word == 0x7e || (0x3c00..=0x3cff).contains(&word) {
            continue;
        }
        if let Some(dst) = branch(word) {
            if forbidden_target(dst) {
                return Err(format!("diagnostic reaches forbidden helper {dst:04X} at {pc:04X}"));
            }
            todo.push((dst, banks));
            if word < 0x1800 {
                todo.push((pc + 1, 0x0f));
            }
        } else if (0x2000..0x2800).contains(&word) || (0x700..=0x7ff).contains(&word) || (0x900..=0x9ff).contains(&word) {
            let next = banks_after(word, banks);
            todo.push((pc + 1, next));
            todo.push((pc + 2, next));
        } else {
            todo.push((pc + 1, banks_after(word, banks)));
        }
    }
    Ok(seen)
}

pub fn build(stock: &[u16], clock: u32) -> Result<Vec<u16>, String> {
    if stock.len() != 2048 || stock[0] != 0x180a || stock[9] != 0x1a96 || stock[10] != 0x1d92 {
        return Err("not the reviewed receiver layout".into());
    }
    if stock[BOOT] != 0x320a || stock[POLL] != 0x2a83 || stock[0x238] != 0x239b || stock[0x462] != 0x2a83 || stock[0x5b0] != 0x01fb {
        return Err("diagnostic stock touch/reset contract mismatch".into());
    }
    if stock[HOOK..].iter().any(|&x| x != 0) {
        return Err("diagnostic reserved ROM overlaps stock words".into());
    }
    let (low, high, stall_low, stall_high) = match clock {
        4_000_000 => (0x9d, 0, 0x1b, 6),
        8_000_000 => (0x39, 1, 0x35, 12),
        _ => return Err("diagnostic clock fixture must be 4000000 or 8000000".into()),
    };
    let overrides = BTreeMap::from([
        ("threshold_low", low), ("threshold_high", high),
        ("stall_low", stall_low), ("stall_high", stall_high),
    ]);
    let source = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("diagnostic.asm")).map_err(|e| e.to_string())?;
    let (hook, labels) = asm::configured(&source, HOOK as u16, &overrides)?;
    let (_, gestures) = crate::link::sources()?;
    let ui_overrides = BTreeMap::from([("hold", 51)]);
    let (ui, _) = asm::configured(&gestures, UI as u16, &ui_overrides)?;
    if hook.len() > UI - HOOK || ui.len() > 2048 - UI {
        return Err("diagnostic hook/UI exceeds reserved ROM".into());
    }
    for name in ["start", "poll"] {
        if !labels.get(name).is_some_and(|&x| (HOOK as u16..UI as u16).contains(&x)) {
            return Err(format!("missing diagnostic {name}"));
        }
    }
    let mut image = stock.to_vec();
    image[BOOT] = 0x1800 | labels["start"];
    image[POLL] = 0x1800 | labels["poll"];
    image[HOOK..HOOK + hook.len()].copy_from_slice(&hook);
    image[UI..UI + ui.len()].copy_from_slice(&ui);
    if image[0x004..=0x009] != stock[0x004..=0x009] || image[0x296..=0x2ef] != stock[0x296..=0x2ef] {
        return Err("diagnostic changed factory interrupt bytes".into());
    }
    for (pc, &word) in hook.iter().enumerate() {
        if (0x1000..0x1800).contains(&word) {
            let dst = usize::from(word & 2047);
            if !(HOOK..HOOK + hook.len()).contains(&dst) && !matches!(dst, 0x462 | 0x5b0 | UI) {
                return Err(format!("diagnostic call at {:04X} targets forbidden helper {dst:04X}", HOOK + pc));
            }
        }
        if let Some(f) = cpu::operand(word) {
            if !matches!(f, 1 | 3 | 5 | 0x0b | 0x0c | 0x11 | 0x12 | 0x14 | 0x15 | 0x26 | 0x27 | 0x3c | 0x40 | 0x5c | 0x5d | 0x60 | 0x61..=0x6f | 0x7c | 0x7d | 0x7e | 0x7f) {
                return Err(format!("diagnostic references unapproved RAM at {:04X}", HOOK + pc));
            }
        }
    }
    let reached = reachable(&image, 0)?;
    if reached.iter().any(|&pc| (0x004..=0x009).contains(&pc) || (0x296..=0x2ef).contains(&pc)) {
        return Err("diagnostic boot path reaches factory ISR".into());
    }
    Ok(image)
}

pub fn validate_saved(stock: &[u16], image: &[u16]) -> Result<(), String> {
    if stock.len() != 2048 || image.len() != 2048 {
        return Err("diagnostic static check requires two 2048-word images".into());
    }
    if image[0] != stock[0] || image[9] != stock[9] || image[10] != stock[10] {
        return Err("saved diagnostic reset vectors differ from stock".into());
    }
    if image[0x004..=0x009] != stock[0x004..=0x009] || image[0x296..=0x2ef] != stock[0x296..=0x2ef] {
        return Err("saved diagnostic changed factory ISR bytes".into());
    }
    if image[BOOT] >> 11 != 3 || image[POLL] >> 11 != 3 {
        return Err("saved diagnostic boot/touch hooks are not GOTOs".into());
    }
    for pc in [BOOT, POLL] {
        let dst = usize::from(image[pc] & 2047);
        if !(HOOK..UI).contains(&dst) || image[dst] == 0 {
            return Err(format!("saved diagnostic hook at {pc:04X} escapes reserved code"));
        }
    }
    let reached = reachable(image, 0)?;
    if reached.iter().any(|&pc| (0x004..=0x009).contains(&pc) || (0x296..=0x2ef).contains(&pc)) {
        return Err("saved diagnostic boot path reaches factory ISR".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(words: &[(usize, u16)]) -> Vec<u16> {
        let mut image = vec![0; 2048];
        for &(pc, word) in words {
            image[pc] = word;
        }
        image
    }

    #[test]
    fn pa3_is_bank_aware_and_rejects_output_direction() {
        assert!(reachable(&program(&[(HOOK, 0x2985), (HOOK + 1, 0x7c)]), HOOK).is_err());
        assert!(reachable(&program(&[(HOOK, 0x2b03), (HOOK + 1, 0x2985), (HOOK + 2, 0x7c)]), HOOK).is_err());
        assert!(reachable(&program(&[(HOOK, 0x2a83), (HOOK + 1, 0x2985), (HOOK + 2, 0x7c)]), HOOK).is_ok());
        assert!(reachable(&program(&[(HOOK, 0x2a83), (HOOK + 1, 0x2b03), (HOOK + 2, 0x2985), (HOOK + 3, 0x7c)]), HOOK).is_ok());
        assert!(reachable(&program(&[(HOOK, 0x2a83), (HOOK + 1, 0x2d85), (HOOK + 2, 0x7c)]), HOOK).is_err());
    }

    #[test]
    fn direct_pcl_and_control_flow_escapes_are_rejected() {
        for word in [0x0082, 0x0182, 0x0882, 0x2802, 0x2c02, 0x008a, 0x007e] {
            assert!(reachable(&program(&[(HOOK, word), (HOOK + 1, 0x7c)]), HOOK).is_err(), "{word:04X}");
        }
        for dst in [0x004, 0x2c2, 0x400, 0x700] {
            assert!(reachable(&program(&[(HOOK, 0x1800 | dst), (HOOK + 1, 0x7c)]), HOOK).is_err(), "{dst:04X}");
        }
        assert!(reachable(&program(&[(HOOK, 0x12f0), (HOOK + 1, 0x7c)]), HOOK).is_err());
        assert!(reachable(&program(&[(HOOK, 0x0302), (HOOK + 1, 0x7c)]), HOOK).is_ok());
    }

    #[test]
    fn skip_on_zero_paths_are_explored() {
        for word in [0x0761, 0x0961, 0x2061, 0x2461] {
            assert!(reachable(&program(&[(HOOK, word), (HOOK + 1, 0x7c), (HOOK + 2, 0x2985)]), HOOK).is_err(), "{word:04X}");
        }
    }

    #[test]
    fn radio_select_and_unknown_port_writes_are_rejected() {
        for word in [0x2e05, 0x0085, 0x0185] {
            assert!(reachable(&program(&[(HOOK, word), (HOOK + 1, 0x7c)]), HOOK).is_err(), "{word:04X}");
        }
        assert!(reachable(&program(&[(HOOK, 0x2a05), (HOOK + 1, 0x7c)]), HOOK).is_ok());
    }

    #[test]
    fn diagnostic_clock_overrides_are_explicit() {
        let source = ".equ threshold_low 0x38\n.equ threshold_high 1\nmovia threshold_low\nmovia threshold_high";
        let values = BTreeMap::from([("threshold_low", 0x9c), ("threshold_high", 0)]);
        let (words, names) = asm::configured(source, 0x660, &values).unwrap();
        assert_eq!(words, [0x329c, 0x3200]);
        assert_eq!(names["threshold_low"], 0x9c);
        assert_eq!(names["threshold_high"], 0);
    }
}
