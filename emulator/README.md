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
five-entry shared call/interrupt stack, TMR0, TC0, touch conversion, virtual
EEPROM and a bit-serial radio FIFO. It is not a cycle-accurate hardware or
RF simulator. Unsupported instructions and flash controller writes fail;
some unmodelled registers behave as RAM.

The CLI starts with erased EEPROM, static inputs and no incoming packets.
It does not replay receiver-specific scenarios. For synthetic stimuli in
Rust, use `Cpu::input_b`, `cpu.board.touch_count` or `cpu.board.enqueue`
between `Cpu::step` calls. See [the machine tests](tests/machine.rs).
