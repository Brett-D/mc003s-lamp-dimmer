use crate::asm;
use std::collections::BTreeMap;

const INIT: usize = 0x3d2;
const SCHEDULER: usize = 0x3dd;
const TOUCH: usize = 0x3e2;
const POLL: usize = 0x232;
const INDICATE: usize = 0x4ec;
const HOOK: usize = 0x64e;
const UI: usize = 0x751;
const TAIL: usize = 0x7fb;
const ACCEPTED: usize = 0x18c;
const PAIR_END: usize = 0x503;
// Only the now-unreachable factory local-touch handler can be reused.
pub const REMOTE: std::ops::Range<usize> = 0x340..0x372;
// The foreground disables INTIE while dark. Stock feedback needs it for
// phase edges, but must not arm the timer during either fault.
const INDICATION: &str = "movr 0x74 0\nbtrsc 0x6f 0\ngoto 0x500\nbsr 0x0b 2\ngoto 0x4ed";

pub fn build(stock: &[u16], clock: u32) -> Result<Vec<u16>, String> {
    if stock.len() != 2048 || stock[0] != 0x180a || stock[9] != 0x1a96 || stock[10] != 0x1d92 {
        return Err("not the reviewed receiver layout".into());
    }
    for (at, expected) in [(INIT, 0x01bc), (SCHEDULER, 0x217a), (TOUCH, 0x133f), (POLL, 0x2a83), (INDICATE, 0x03f4), (0x236, 2), (0x194, 0x3264), (0x1ba, 0x01c0)] {
        if stock[at] != expected {
            return Err(format!("full candidate stock contract mismatch at {at:04X}"));
        }
    }
    if stock[HOOK..].iter().any(|&x| x != 0) {
        return Err("full candidate reserved ROM overlaps stock words".into());
    }
    if clock != 8_000_000 {
        return Err("receiver CPU cadence is verified nominal 8 MHz; no alternate clock image is offered".into());
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let (_, gestures) = crate::link::sources()?;
    let ui_overrides = BTreeMap::from([("hold", 51), ("minimum", 20), ("minimum_next", 21), ("validate_event", 0), ("clear_wait_releases", 0), ("validate_level", 0), ("ui_fault_latch", 0), ("ui_fault_direct", 1)]);
    let (ui, ui_labels) = asm::configured(&gestures, UI as u16, &ui_overrides)?;
    let remote_source = std::fs::read_to_string(root.join("remote.asm")).map_err(|e| e.to_string())?;
    let clear_timers = *ui_labels.get("clear_timers").ok_or("missing UI timer reset")?;
    let (remote, entries) = asm::configured(&remote_source, REMOTE.start as u16,
        &BTreeMap::from([("ui", UI as u16), ("clear_timers", clear_timers)]))?;
    if remote.len() != REMOTE.len() || stock[ACCEPTED] != 0x19de || stock[PAIR_END] != 0x00c0
        || stock[0x33e] != 0x1e08 || stock[0x388] != 0x7c || stock[0x18b] != 0xb9
        || stock[0x387] != 0x82 || stock[0x389] != 0xf4
    {
        return Err("remote hook violates the retired touch or packet dispatch layout".into());
    }
    for name in ["accepted", "paired", "service_ui"] {
        if !entries.get(name).is_some_and(|&pc| REMOTE.contains(&usize::from(pc))) {
            return Err(format!("missing remote {name} entry"));
        }
    }
    for (pc, &word) in stock.iter().enumerate() {
        // The old touch-only computed jump at 0387 owns table 0647..064A.
        if pc != TOUCH && !(0x33f..0x389).contains(&pc) && !(0x647..=0x64a).contains(&pc)
            && (0x1000..0x2000).contains(&word) && (0x33f..0x389).contains(&usize::from(word & 2047))
        {
            return Err(format!("unexpected stock branch into retired touch handler at {pc:04X}"));
        }
    }
    let source = std::fs::read_to_string(root.join("full.asm")).map_err(|e| e.to_string())?;
    let (hook, labels) = asm::configured(&source, HOOK as u16,
        &BTreeMap::from([("service_ui", entries["service_ui"])]))?;
    let indication = asm::assemble_at(INDICATION, TAIL as u16)?;
    if hook.len() > UI - HOOK || ui.len() > TAIL - UI || indication.len() != 2048 - TAIL {
        return Err(format!("full hook/UI exceeds reserved ROM: hook {}, UI {}, limits {} / {}", hook.len(), ui.len(), UI - HOOK, TAIL - UI));
    }
    for name in ["init", "scheduler", "touch", "poll"] {
        if !labels.get(name).is_some_and(|&x| (HOOK as u16..UI as u16).contains(&x)) {
            return Err(format!("missing full {name} entry"));
        }
    }
    if stock[0x33f] != 0x2f03 || hook[usize::from(labels["touch"]) - HOOK] != stock[0x33f] {
        return Err("touch entry must restore the stock RP1 clear before saving STATUS".into());
    }
    let mut image = stock.to_vec();
    for (at, name) in [(INIT, "init"), (SCHEDULER, "scheduler"), (TOUCH, "touch"), (POLL, "poll")] {
        image[at] = 0x1800 | labels[name];
    }
    image[INDICATE] = 0x1800 | TAIL as u16;
    image[ACCEPTED] = 0x1800 | entries["accepted"];
    image[PAIR_END] = 0x1800 | entries["paired"];
    image[REMOTE].copy_from_slice(&remote);
    image[HOOK..HOOK + hook.len()].copy_from_slice(&hook);
    image[UI..UI + ui.len()].copy_from_slice(&ui);
    image[TAIL..].copy_from_slice(&indication);
    for (i, (&before, &after)) in stock.iter().zip(&image).enumerate() {
        if i < HOOK && ![INIT, SCHEDULER, TOUCH, POLL, INDICATE, ACCEPTED, PAIR_END].contains(&i)
            && !REMOTE.contains(&i) && before != after {
            return Err(format!("full candidate changed stock word {i:04X}"));
        }
    }
    if image[0x004..=0x009] != stock[0x004..=0x009]
        || image[0x296..=0x2ef] != stock[0x296..=0x2ef]
        || image[0x194..=0x1d2] != stock[0x194..=0x1d2] {
        return Err("full candidate changed factory ISR or dimming bytes".into());
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_click_uses_requested_power_not_the_pairing_indicator_level() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = std::fs::read_to_string(root.join("remote.asm")).unwrap();
        let (words, labels) = asm::symbols(&source, REMOTE.start as u16).unwrap();
        let mut p = vec![0; 2048];
        p[REMOTE].copy_from_slice(&words);
        // Stop at the existing dimmer, off or ordinary dispatch entry.
        for (request, guard, seq, command, endpoint) in [
            (0, 0, 1, 0x49, 0x194), (41, 0, 1, 0x49, 0x1ba),
            (0, 1, 1, 0x49, 0x194), (0, 1, 0, 0x44, 0x1de),
            (0, 1, 0, 0x45, 0x1de),
        ] {
            let mut c = crate::cpu::Cpu::full();
            c.pc = usize::from(labels["accepted"]);
            c.ram[0x47] = 0xdd;
            c.ram[0x4d] = command;
            c.ram[0x4f] = 255;
            c.ram[0x39] = seq;
            c.ram[0x43] = guard;
            c.ram[0x40] = 35;
            c.ram[0x62] = request;
            c.ram[0x63] = 41;
            c.ram[0x6f] = 0;
            for _ in 0..32 {
                if !REMOTE.contains(&c.pc) { break; }
                c.step(&p).unwrap();
            }
            assert_eq!(c.pc, endpoint);
            assert_eq!(c.ram[0x43], 0);
            if endpoint == 0x194 {
                assert_eq!(c.ram[0x40], 41);
            }
        }
    }

    #[test]
    fn full_hook_fits_reserved_rom() {
        let source = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("full.asm")).unwrap();
        let (hook, _) = asm::configured(&source, HOOK as u16, &BTreeMap::from([("threshold_low", 0xe2), ("threshold_high", 4)])).unwrap();
        assert!(hook.len() <= UI - HOOK, "hook {} limit {}", hook.len(), UI - HOOK);
    }

    #[test]
    fn tick_uses_one_coherent_tmr0_sample() {
        let source = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("full.asm")).unwrap();
        let (hook, labels) = asm::configured(&source, HOOK as u16, &BTreeMap::new()).unwrap();
        let tick = &hook[usize::from(labels["tick"] - HOOK as u16)..usize::from(labels["service"] - HOOK as u16)];
        assert_eq!(tick.iter().filter(|&&word| crate::cpu::operand(word) == Some(1)).count(), 1);
        assert!(tick.contains(&0x5ee));
        assert!(tick.contains(&0x387c));
    }

    #[test]
    fn poll_timeout_is_independent_of_saved_context() {
        let source = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("full.asm")).unwrap();
        let (hook, labels) = asm::configured(&source, HOOK as u16, &BTreeMap::new()).unwrap();
        let poll = &hook[usize::from(labels["poll"] - HOOK as u16)..];
        assert!(!poll.iter().any(|&word| crate::cpu::operand(word) == Some(0x7d)));
        assert_eq!(poll.iter().filter(|&&word| crate::cpu::operand(word) == Some(0x7c)).count(), 2);
        assert!(!poll.iter().any(|&word| matches!(crate::cpu::operand(word), Some(0x20 | 0x21))));
        assert!(poll.contains(&0x8aa));
        assert!(poll.contains(&0x8ab));
        assert!(poll.contains(&0x222b));
        assert!(poll.contains(&0x1a33));
        assert!(poll.windows(3).any(|w| w == [0xfc, 0x1000 | labels["tick"], 0x37c]));
    }

    #[test]
    fn completed_touch_clears_both_poll_counters() {
        let source = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("full.asm")).unwrap();
        let (hook, labels) = asm::configured(&source, HOOK as u16, &BTreeMap::new()).unwrap();
        let touch = &hook[usize::from(labels["touch"] - HOOK as u16)..usize::from(labels["save"] - HOOK as u16)];
        assert!(touch.windows(2).any(|w| w == [0x1aa, 0x1ab]));
        let poll_done = &hook[usize::from(labels["poll_done"] - HOOK as u16)..];
        assert_eq!(poll_done, [0x2a83, 0x1a33]);
    }

    #[test]
    fn restore_preserves_w_and_status() {
        let source = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("full.asm")).unwrap();
        let (hook, labels) = asm::configured(&source, HOOK as u16, &BTreeMap::new()).unwrap();
        let restore = &hook[usize::from(labels["restore"] - HOOK as u16)..usize::from(labels["tick"] - HOOK as u16)];
        assert_eq!(restore, [0xd7d, 0x83, 0xdfc, 0xd7c, 0x7c]);
    }

    #[test]
    fn edge_watchdog_tracks_serviced_option_transitions() {
        let source = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("full.asm")).unwrap();
        let (hook, labels) = asm::configured(&source, HOOK as u16, &BTreeMap::new()).unwrap();
        let edge = &hook[usize::from(labels["edge_sample"] - HOOK as u16)..usize::from(labels["edge_watchdog"] - HOOK as u16)];
        assert!(edge.contains(&0x0d01));
        assert!(edge.contains(&0xbef));
        assert!(edge.contains(&0x1d0));
        assert!(edge.contains(&0x25ef));
    }

    #[test]
    fn indication_gate_preserves_stock_counter_z() {
        let mut p = vec![0; TAIL];
        p.extend(asm::assemble_at(INDICATION, TAIL as u16).unwrap());
        for counter in [0, 6] {
            for flags in [0, 1, 9] {
                let mut c = crate::cpu::Cpu::machine();
                c.pc = TAIL;
                c.ram[0x74] = counter;
                c.ram[0x6f] = flags;
                for _ in 0..5 {
                    if c.pc < TAIL { break; }
                    c.step(&p).unwrap();
                }
                assert_eq!(c.pc, if flags == 0 { 0x4ed } else { 0x500 });
                assert_eq!(c.ram[0x0b] & 4 != 0, flags == 0);
                assert_eq!(c.ram[3] & 4 != 0, counter == 0);
            }
        }
    }
}
