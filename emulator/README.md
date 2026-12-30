# MC003S offline emulator

This is the timed Rust CPU and board model used for lamp receiver analysis.
It runs entirely in memory. No device, vendor tools, ROM or external crates
are needed for the demo or tests.

From this directory with Rust 1.88 or newer and Cargo:

```text
cargo run --offline -- demo
cargo test --offline
cargo run --offline -- run my-program.bin 50000
```

`demo` builds a tiny synthetic program in memory. It starts TMR0 near
overflow, handles one interrupt, returns and sleeps. Expect `stop=sleep
steps=15 cycles=18 interrupts=1`. Try `demo 5` to stop early.

`run FILE [STEPS]` reads your own local program: **exactly 4096 bytes**,
2048 little-endian 16-bit slots with the top two bits of each slot clear.
Execution starts at word zero. Keep private inputs outside the repository.
Neither command prints file paths, program words, registers, EEPROM contents
or packet bytes. No state is saved.

Both commands default to 100,000 steps and accept 1 to 10,000,000. A step
is one instruction or interrupt entry, not necessarily one cycle. Reaching
the limit or sleeping without an enabled wake event is a normal stop.
Invalid inputs and execution errors exit nonzero.

## Model limits

The model covers a subset of the native instruction set, banked RAM, a
five-entry shared call/interrupt stack, TMR0, TC0, TP0, touch conversion, virtual
EEPROM and a bit-serial radio FIFO. It is not a cycle-accurate hardware or
RF simulator. Unsupported instructions and flash controller writes fail;
some unmodelled registers behave as RAM.

The CLI starts with erased EEPROM, static inputs and no incoming packets.
It does not replay receiver-specific scenarios. For synthetic stimuli in
Rust, use `Cpu::input_b`, `cpu.board.touch_count` or `cpu.board.enqueue`
between `Cpu::step` calls. See [the machine tests](tests/machine.rs).

### Timing and interrupt flags

- **TP0:** Only the observed 8-bit mode is modelled. Set `112h = 41h`
  (Fcpu/8) before enabling `111h` bit 7 with bits 5 and 0 clear. Loading
  `113h = 99h` resets the divider. The first overflow takes
  `(256 - 153) * 8 = 824` running CPU cycles. It sets bit 4 of `0Ch` and
  wraps the counter to zero. Software must reload it to repeat that interval.
- **INTFLAG:** CPU reads return `0Ch & 0Bh` (WL2610G core manual, section
  6.10). Reading does not clear disabled sources. `cpu.ram[0x0c]` holds
  the raw pending flags, separate from the CPU-visible value.
- **Touch:** Set `cpu.board.touch_latency` before a scan. It defaults to 12
  CPU cycles; 6000 and 8192 are synthetic timing cases, not measured values.
  `cpu.board.stalled_touch = true` freezes conversion progress until cleared.

### RAM hypothesis and radio fixtures

The upper-bank ranges `120h..13Fh` and `1A0h..1BFh` are treated as
zero-read, discard-write locations. This is a hypothesis, not a verified
silicon property. For comparison, `cpu.legacy_ram_mirror = true` restores
the old aliases to `20h..3Fh` and `A0h..BFh`, respectively. Offsets
`70h..7Fh` remain common RAM in all four banks under either model.

`Board::enqueue` forces bytes into the receive FIFO. It bypasses tuning
and does **not** establish that an over-the-air packet would be received.
A reception replay must check CE high on PA0, RX enabled (radio register
15 bit 7), a matching channel and sufficient dwell on that channel. It
must also model RX enable clearing automatically after a valid packet.
The forced FIFO fixture does not perform that auto-clear.
