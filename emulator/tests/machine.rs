use mc003s_emulator::{decode, Cpu, Program};

fn program(words: &[u16]) -> Program {
    let mut p = [0; 2048];
    p[..words.len()].copy_from_slice(words);
    p
}

fn run(words: &[u16]) -> Cpu {
    let p = program(words);
    let mut cpu = Cpu::default();
    for _ in 0..100 {
        cpu.step(&p).unwrap();
        if cpu.waiting() {
            return cpu;
        }
    }
    panic!("synthetic program did not sleep");
}

#[test]
fn image_requires_exact_length_and_checks_even_unreachable_words() {
    let mut bytes = [0; 4097];
    bytes[..2].copy_from_slice(&[0x07, 0x32]);
    bytes[4095] = 0x3f;
    assert!(decode(&bytes).is_err());
    assert!(decode(&bytes[..4095]).is_err());
    let p = decode(&bytes[..4096]).unwrap();
    assert_eq!((p[0], p[2047]), (0x3207, 0x3f00));
    bytes[4095] = 0x40;
    assert!(decode(&bytes[..4096]).is_err());
}

#[test]
fn indirect_and_common_ram() {
    let c = run(&[
        0x32a0, 0x84, 0x3256, 0x80, 0x2a83, 0x320, 0xf1, 0x2e83, 0x371, 0xa1, 6,
    ]);
    assert_eq!((c.ram[0x20], c.ram[0xa0], c.ram[0x21]), (0, 0x56, 0x56));
}

#[test]
fn upper_ram_hypothesis_applies_to_direct_and_indirect_access() {
    for bank in [2, 3] {
        for legacy in [false, true] {
            let mut c = Cpu::default();
            c.legacy_ram_mirror = legacy;
            c.ram[3] = 0x80 | (bank << 5);
            let lower = if bank == 2 { 0x20 } else { 0xa0 };
            c.ram[4] = lower + 0x1f;
            c.ram[usize::from(lower)] = 9;
            c.ram[usize::from(lower + 0x1f)] = 10;
            let p = program(&[
                0x3207, 0xa0, 0x3208, 0x80, // Write the first and last slots.
                0x320, 0xf0, 0x300, 0xff, // Read both back into common RAM.
            ]);
            for _ in 0..8 {
                c.step(&p).unwrap();
            }
            let base = usize::from(lower);
            let observed = (c.ram[base], c.ram[base + 0x1f], c.ram[0x70], c.ram[0x7f]);
            assert_eq!(observed, if legacy { (7, 8, 7, 8) } else { (9, 10, 0, 0) });
        }
    }
}

#[test]
fn intflag_reads_mask_without_losing_disabled_pending_sources() {
    let mut c = Cpu::default();
    c.ram[12] = 0x11;
    c.ram[11] = 1;
    let p = program(&[
        0x30c, 0xa0, // Read with only TMR0 enabled.
        0x2a0b, 0x30c, 0xa1, // Enable TP0 and read again, GIE still clear.
    ]);
    for _ in 0..5 {
        c.step(&p).unwrap();
    }
    assert_eq!((c.ram[0x20], c.ram[0x21], c.ram[12]), (1, 0x11, 0x11));
}

#[test]
fn flag_preservation_and_wrap() {
    let c = run(&[0x32ff, 0x3801, 0x32ff, 0xa0, 0x9a0, 0x3fff, 0xca0, 6]);
    assert_eq!(c.ram[0x20], 1);
    assert_eq!(c.ram[3] & 7, 6);
    assert_eq!(c.cycles, 8);
}

#[test]
fn masked_interrupt_wake_and_return() {
    let mut c = Cpu::default();
    let p = program(&[6, 0x320a, 0xa0, 6, 0x2c8c, 0x7e]);
    c.ram[11] = 0x82;
    c.ram[0x8f] = 1;
    c.step(&p).unwrap();
    c.input_b(2);
    assert!(c.waiting());
    assert!(c.step(&p).is_err());
    c.input_b(3);
    assert!(!c.waiting());
    for _ in 0..5 {
        c.step(&p).unwrap();
    }
    assert_eq!(
        (c.interrupts, c.ram[0x20], c.pc, c.ram[11]),
        (1, 10, 3, 0x82)
    );
}

#[test]
fn calls_and_interrupts_share_five_stack_entries() {
    let c = run(&[0x1003, 0xa0, 6, 0x1005, 0x7c, 0x3c2a]);
    assert_eq!((c.ram[0x20], c.peak_depth), (42, 2));
    let mut c = Cpu::default();
    let p = program(&[0x1000]);
    for _ in 0..5 {
        c.step(&p).unwrap();
    }
    c.ram[11] = 0x81;
    c.ram[12] = 1;
    assert!(c.step(&p).unwrap_err().contains("stack limit"));
}

#[test]
fn rejects_underflow_and_unsupported_instructions() {
    for word in [0x7c, 0x7e, 0x3c42, 0x3fff] {
        assert!(Cpu::default().step(&program(&[word])).is_err());
    }
}

#[test]
fn eeprom_write_read_erase_are_tracked_in_memory() {
    let c = run(&[
        0x2b03, // Select bank 2.
        0x3207, 0x8d, 0x325a, 0x8e, 0x3202, 0x90, // Write.
        0x18e, 0x3201, 0x90, // Clear the data register, then read back.
        0x3204, 0x90, 6, // Erase.
    ]);
    assert_eq!(c.board.eeprom_ops, [(2, 7), (1, 7), (4, 7)]);
    assert_eq!(
        (c.ram[0x10e], c.board.eeprom[7], c.ram[0x110]),
        (0x5a, 0xff, 0)
    );
}

#[test]
fn tmr0_pauses_for_two_cycles_after_the_write_instruction() {
    let mut c = Cpu::default();
    c.ram[0x81] = 8;
    let p = program(&[0x32ff, 0x81, 0, 0, 0]);
    for _ in 0..4 {
        c.step(&p).unwrap();
    }
    assert_eq!((c.ram[1], c.ram[12]), (255, 0));
    c.step(&p).unwrap();
    assert_eq!((c.ram[1], c.ram[12]), (0, 1));
}

#[test]
fn tp0_interrupt_follows_824_cycles_and_requires_software_reload() {
    let mut c = Cpu::default();
    c.board.write(&mut c.ram, 0x112, 0x41).unwrap();
    c.board.write(&mut c.ram, 0x113, 0x99).unwrap();
    c.board.write(&mut c.ram, 0x111, 0x80).unwrap();
    c.ram[11] = 0x90;
    let p = program(&[]);
    for _ in 0..823 {
        c.step(&p).unwrap();
    }
    assert_eq!((c.ram[0x113], c.ram[12]), (0xff, 0));
    c.step(&p).unwrap();
    assert_eq!((c.cycles, c.ram[0x113], c.ram[12]), (824, 0, 0x10));
    c.step(&p).unwrap();
    assert_eq!((c.pc, c.interrupts), (4, 1));
    c.board.advance(&mut c.ram, 8);
    assert_eq!(c.ram[0x113], 1);
    c.board.write(&mut c.ram, 0x113, 0x99).unwrap();
    c.board.advance(&mut c.ram, 7);
    assert_eq!(c.ram[0x113], 0x99);
    c.board.advance(&mut c.ram, 1);
    assert_eq!(c.ram[0x113], 0x9a);
}

#[test]
fn tp0_rejects_other_modes_and_stops_when_disabled() {
    let mut c = Cpu::default();
    assert!(c.board.write(&mut c.ram, 0x111, 0x80).is_err());
    c.board.write(&mut c.ram, 0x112, 0x41).unwrap();
    for mode in [0x81, 0xa0] {
        assert!(c.board.write(&mut c.ram, 0x111, mode).is_err());
    }
    c.board.write(&mut c.ram, 0x111, 0x80).unwrap();
    assert!(c.board.write(&mut c.ram, 0x112, 0).is_err());
    c.board.advance(&mut c.ram, 24);
    c.board.write(&mut c.ram, 0x111, 0).unwrap();
    c.board.advance(&mut c.ram, 24);
    assert_eq!(c.ram[0x113], 3);
}

#[test]
fn long_touch_conversions_can_stall_and_resume() {
    for latency in [6000, 8192] {
        let mut c = Cpu::default();
        c.board.touch_latency = latency;
        c.board.write(&mut c.ram, 0x195, 0xc0).unwrap();
        c.board.stalled_touch = true;
        let p = program(&[]);
        for _ in 0..latency {
            c.step(&p).unwrap();
        }
        assert_eq!((c.ram[0x195], c.ram[13], c.board.scans), (0xc0, 0, 0));
        c.board.stalled_touch = false;
        for _ in 0..latency - 1 {
            c.step(&p).unwrap();
        }
        assert_eq!((c.ram[0x195], c.ram[13], c.board.scans), (0xc0, 0, 0));
        c.step(&p).unwrap();
        assert_eq!((c.ram[0x195], c.ram[13], c.board.scans), (0x80, 1, 1));
    }
}

fn read_fifo(c: &mut Cpu) -> Result<u8, String> {
    let mut value = 0;
    c.board.write(&mut c.ram, 5, 16)?;
    c.board.write(&mut c.ram, 5, 0)?;
    for bit in (0..16).rev() {
        let data = ((0xe400u16 >> bit) as u8 & 1) << 1;
        c.board.write(&mut c.ram, 5, data)?;
        c.board.write(&mut c.ram, 5, data | 32)?;
        if bit < 8 {
            value = (value << 1) | ((c.board.port(&c.ram, 5) >> 1) & 1);
        }
    }
    Ok(value)
}

#[test]
fn radio_spi_delivers_length_then_payload_and_clears_ready() {
    let mut c = Cpu::default();
    c.board.enqueue(&[0xa5], true).unwrap();
    assert!(c.board.enqueue(&[], false).is_err());
    assert_eq!(c.board.radio[96], 0x80);
    assert_eq!(read_fifo(&mut c).unwrap(), 1);
    assert_eq!(c.board.radio[97], 0x40);
    assert_eq!(read_fifo(&mut c).unwrap(), 0xa5);
    assert_eq!((c.board.packets, c.board.radio[97]), (1, 0));
    assert!(read_fifo(&mut c).is_err());
}
