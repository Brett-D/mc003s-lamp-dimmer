# MC003S lamp dimmer and wireless remote

Can a tap on the lamp toggle power instead of cycling through brightness levels, without changing the rotary remote?

**The remote can probably stay stock.** Its firmware builds distinct messages for the two dial directions, a short press and a sustained press. The dial messages describe steps, not an absolute brightness value. The next question is where the lamp interprets those messages and its own touch input.

This is an investigation of one board set, not replacement firmware. The remote has one credible full capture, not two independent matching reads. The receiver has since been read and stock-restored on the bench; see the [Pico programming guide](pico/README.md) for the generic tool, backup procedure and evidence limits.

[Hardware](#hardware) · [Input handling](#input-handling) · [Radio payload](#radio-payload) · [Firmware map](#firmware-map) · [Readout comparison](#readout-comparison) · [Open questions](#open-questions) · [Pico programmer](pico/README.md)

Agents: start with the repository-root [AGENTS.md](AGENTS.md) and the [Pico programming runbook](pico/AGENTS.md) for safe wiring, read-only diagnostics, explicit write/recovery steps, and the canonical firmware workflow. These are discoverable instructions for future agents; nested Pico guidance is linked from the root.

The [unified Pico programmer/reader source and host CLI](pico/unified/README.md) is published; it includes explicit addressing, ROM and EEPROM operations, stock rollback and public-safe build instructions.

The [USBROM/2 v2 source and agent guide](pico/usb/README.md) adds selected-image upload over USB without rebuilding the Pico firmware; its generated fixtures are synthetic and must not be installed on hardware.

The comprehensive [firmware, radio and programmer learnings](LEARNINGS.md) records the physical A/B, Review 10 offline results, remaining review gaps and public-safe programmer/USB protocol.

## Hardware

| Board marking | Observations | What remains uncertain |
| --- | --- | --- |
| MC003S-TX V3.0 | Battery-powered rotary remote, U10 (16 pins), Y2, PCB antenna, J2 (five pads) | Exact U10 part number |
| MC003S-RX V2.0 | Lamp receiver daughterboard, U8 (16 pins), Y1, PCB antenna, J1 (five pads) | U8 identity, J1 pinout and division of control between boards |
| MC003S V3.0 | Lamp main board, touch spring, CT3053 and Q1 | Touch signal routing and power-stage control logic |

> [!WARNING]
> The lamp contains mains circuitry. Do not assume the receiver is isolated, or connect a USB programmer, logic analyzer or grounded test equipment to an energized lamp. The remote's J2 mapping is **not** a pinout for the lamp's J1. The bench observations below apply only to the battery remote, separate from the lamp.

The remote reported family ID `0x3F1A`. Its SOP16 layout, 12 MHz crystal, programming signals and memory organization are consistent with a **WL2610G-compatible 2.4 GHz radio MCU**. The receiver also reported `0x3F1A`; `0x3F25` is another known family ID, not silicon proof, and uses different vendor routines. The tested programmer is for the `0x3F1A` variant only; the remote's J2 and receiver's J1 are different physical headers.

See the [current receiver J1 four-GPIO power diagram](pico/images/pico-w-j1-current-power.svg) and the [historical remote J2 signal photo](pico/images/Pico-W-J2-wiring.png). The photo's J2-4 “leave open” note is historical and is **not** current receiver power wiring.

### Remote J2 bench notes

Pad numbers follow the numbering used during this investigation, not a guaranteed orientation for other revisions. Check continuity rather than inferring which end is pad 1.

| Remote pad | Observed function | Pico W bench connection |
| --- | --- | --- |
| J2-1 | Data / SDA, U10 pin 9 | GP2 through 1 kOhm |
| J2-2 | Clock / SCK, U10 pin 8 | GP3 through 1 kOhm |
| J2-3 | Mode / MODEL, U10 pin 6 | GP4 through 1 kOhm |
| J2-4 | Remote VDD | Switched regulated 3.3 V; GP5 sensed the rail through 10 kOhm |
| J2-5 | Ground | Common ground |

The remote battery was removed. GP5 was an input, not a power source. The digital sense line can detect loss of power but cannot rule out a brief brownout. The signal labels are not evidence of a standard I2C interface.

## Input handling

The port assignments below come from the direct capture, the compatible MCU register map and offline simulation. They are port names, not package pin numbers. The direction labels are intentionally neutral: the physical knob orientation and the lamp's response have not been measured against these bytes.

| Input | Firmware behavior | Evidence |
| --- | --- | --- |
| PB6 and PB5 | Two phases of a quadrature encoder | The decoder samples both bits, ignores unchanged states and shifts changed states into a six-bit history. |
| PB3 | Active-low push button | A counter advances while low. Releasing it before the threshold selects the short-press path. |
| Sustained PB3 low | A separate event at 200 button polls | The counter resets on threshold. This is a poll count, not a measured duration in milliseconds. |

The interrupt handler maintains separate flags for dial and button processing. The main loop also maintains an inactivity countdown and enters sleep once the countdown and pending send count are both zero.

### Offline input traces

These are simulated samples in `PB5:PB6` bit order, not captured RF traffic. The simulation followed the input, event and packet routines, substituting a log for hardware radio writes and skipping delay loops.

| Input sequence | Result |
| --- | --- |
| `00 -> 01 -> 11` or `11 -> 10 -> 00` | Direction A, command `45` |
| `00 -> 10 -> 11` or `11 -> 01 -> 00` | Direction B, command `44` |
| Button low for 1 or 199 polls, then high | Short press, command `49` |
| Button low for 200 polls | Sustained-press message, type `EE` |
| Button low for 201 polls, then high | The model also produced a short-press event on release after the counter restarted. This edge case needs a hardware check. |

## Radio payload

The firmware assembles **eight bytes** in RAM at `0x2C` through `0x33`. The transmit routine writes a length of `08` to the radio FIFO, followed by those bytes. The length is not part of the eight-byte payload.

```text
Offset       0    1    2    3    4    5    6    7
Dial A       DD   i0   i1   i2   00   nn   45   00
Dial B       DD   i0   i1   i2   00   nn   44   00
Short press  DD   i0   i1   i2   00   nn   49   00
Hold         EE   i0   i1   i2   00   nn   00   00
```

- `i0 i1 i2` are three constants from the sampled remote. They may identify the transmitter; comparison with another unit is needed. The actual values are omitted.
- `nn` increments when a new event is assembled, not on every retry.
- Each event sets the pending transmit count to ten. A later event can replace the buffer before all ten sends occur.

The firmware writes `0x26` to radio register 15 and `0x01` to register 14 on the transmit path. This is consistent with the WL2610G transmit sequence. The table describes the software payload, **not** the complete on-air frame. Pairing behavior, packet reception, and whether a hold initiates pairing are unconfirmed.

## Firmware map

Addresses are **word addresses**. The capture contains 2,048 14-bit words stored in little-endian 16-bit slots (4,096 bytes). Multiply a word address by two to get its file offset. The native opcode encodings differ from ordinary PIC16 machine code; the comparison used a related HS16F3211 compiler listing and its translated assembler output.

| Word address | Interpretation |
| --- | --- |
| `0x0000` | Reset branch via `0x000A` to `0x062D` |
| `0x0004` | Interrupt context save and branch to `0x06B8` |
| `0x0010–0x0012` | Three constant-return entries used by the packet builder |
| `0x0025–0x05BF` | 1,435 consecutive zero words in the direct capture |
| `0x05F4` | Radio register write helper |
| `0x0620` | Transmit sequence |
| `0x062D` | Startup and RAM initialization |
| `0x064A` | FIFO length and payload transfer |
| `0x0663` | Port initialization, including input mask `0x68` for PB6, PB5 and PB3 |
| `0x067E` | Packet assembly and event counter increment |
| `0x069B` | Bit-serial byte output |
| `0x06B8–0x06DE` | Interrupt processing and return |
| `0x06DF` | Button polling and hold threshold |
| `0x0710` | Encoder state history and direction detection |
| `0x0745` | Radio initialization |
| `0x0797` / `0x07A3` | Application initialization / event loop |
| `0x07F6` | Sleep instruction |

There are 612 nonzero words. That is not a code-size measurement: zero can also mean a valid instruction. All 68 decoded calls and 86 unconditional jumps land on nonzero words. This supports the interpretation but does not prove that every bit was captured correctly.

## Readout comparison

The first reader set the starting address once and advanced after each word. A short probe instead selected each address explicitly. The reset vector agreed, but the two important branch destinations did not.

| Word address | Sequential capture | Direct probe | Full direct capture |
| --- | --- | --- | --- |
| `0x0000` | `180A` | `180A` | `180A` |
| `0x000A` | `1E2D` | `1E2D` | `1E2D` |
| `0x062D` | `3FFA` | `01FA` | `01FA` |
| `0x06B8` | `2FFF` | `2E83` | `2E83` |

The probe repeated `0x0000` and `0x062D` with identical results. The full direct capture also has a coherent interrupt return, a matching GPIO direction mask, and control flow connecting the inputs to the transmit routine.

| Comparison across all 2,048 words | Result |
| --- | ---: |
| Matching words | 490 |
| Differing words | 1,558 |
| First difference | `0x01DD` |
| Bits set only in the sequential capture | 15,072 |
| Bits set only in the direct capture | 0 |

**The error is one-sided.** Every differing bit is high in the sequential capture and low in the direct one. This is consistent with a systematic readout problem. It does not isolate the cause: data-line turnaround, sampling time, supply stability and address advancement have not been separated experimentally. The two identical sequential files were not two confirmed independent acquisitions.

### Reader lessons

The Pico W reader uses software-timed GPIO and buffers the result before sending it over USB. The direct mode selects each word individually, servicing USB between groups of eight. It checks the expected configuration before proceeding. Some attempts instead returned all ones or repeated the reset vector as configuration data; those are failed acquisitions, not alternate firmware.

Fixes to the local reader included making buffered replay reachable, resending its configuration before the data, separating address-probe output from full-dump output, monitoring target power, and preventing an explicitly requested replay from counting as a fresh verification read. A reset-path plausibility check rejects the original sequential image. These checks do not replace a second acquisition.

For verification, prefer explicit addressing. Require two consecutive matching configuration reads with a clear protection state, check power through the final sample, then compare a fresh descending-address pass with the ascending pass by **address**, not arrival order. Record every mismatch rather than combining the two images. A replay or a copy of the same file is not independent evidence.

If the reads disagree, inspect clock, mode, data and power sense together. The reader samples once about 4 microseconds after the falling edge and enables a weak data pull-up. Check the actual data-valid window before changing timing. RP2040 PIO could make sampling more consistent if timing variation proves significant.

## Open questions

1. Does a second full direct capture match all 2,048 words?
2. Which physical dial direction maps to each command, and what does the receiver do on a sustained press?
3. Which board handles the lamp's touch spring, remembers brightness and controls dimming? U8/J1 is the local capacitive-touch/radio/dimmer controller; U10/J2 is a separate rotary transmitter. The receiver J1 has been mapped on the examined board (see the [Pico guide](pico/README.md)), but routing, polarity and timing at the actual touch/output remain unverified.
4. Can the lamp implement tap-to-toggle, hold-to-dim and restoration of the previous brightness while preserving stock remote behavior? These are design goals, not implemented features.

## References and scope

- [WL2610G user manual v1.2](http://meshstar.cn/download/2.4G%E7%A7%81%E6%9C%89%E5%8D%8F%E8%AE%AE/WL2610G%E7%94%A8%E6%88%B7%E6%89%8B%E5%86%8CV1.2.pdf) - transceiver, FIFO and radio registers.
- [WL2610G MCU core manual v1.4](http://meshstar.cn/download/%E9%80%9A%E7%94%A8MCU/WL2610G%20MCUCORE%E7%94%A8%E6%88%B7%E6%89%8B%E5%86%8CV1.4.pdf) - memory organization, port banking and interrupt behavior.
- [Manufacturer documentation index](http://meshstar.cn/support.html) - alternate source for both manuals.

This repository publishes original observations, analysis and a generic programmer. It does not distribute manufacturer firmware, raw dumps, vendor tools, device-specific identifiers or a verified recovery image. No changes were written to the remote; the receiver's stock restore was observed on the bench, not a demonstration of normal lamp operation. The modified lamp candidate is separate and is not included.
