# WL2610G Pico W programmer

This is a generic Raspberry Pi Pico W programmer for the WL2610G-compatible receiver variant reporting `0x3F1A`. It runs from Pico SRAM, not Pico flash. The public firmware contains no ROM image, config, EEPROM, pairing data, trim, hashes or private paths. Backups and input images are supplied by the user at runtime, and writes require a complete typed `ARM-*` token. Read-only operations are the default starting point.

Agents: use the [Pico programming runbook](AGENTS.md) for the operational checklist, legacy `S`/`G` diagnostic pitfalls, and explicit abort and rollback rules. The [root agent instructions](../AGENTS.md) link here as well.

The [unified programmer/reader source and host CLI](unified/README.md) is now published in `pico/unified`. It adds explicit address/ROM-word operations, EEPROM read/write/erase/verify, selected full images and stock rollback; see its README for canonical SRAM build and private backup inputs.

The [USBROM/2 v2 source and host CLI](usb/README.md) adds USB selected-image staging and explicit ARM matching the target, prior and transaction tag. Its synthetic fixtures are offline-only and must not be installed on hardware.

The [feature checklist](AGENTS.md#feature-checklist) distinguishes implemented public operations from missing standalone host commands. It covers ID/config/info/trim, explicit ROM addressing, full images and ROM-only boundaries, EEPROM read/write/verify, raw backups, erase modes and stock rollback.

> [!CAUTION]
> Mains and USB must never coexist. The low-voltage side may not be isolated. Disconnect mains, let stored energy discharge safely, and isolate the receiver logic board from the mains stage before connecting a Pico, computer or analyzer. Do not probe energized mains. Verify header orientation and continuity on each board. Do not connect target power and Pico 3V3 OUT together. An incorrect pulse or image can permanently damage the chip.

## Scope and evidence

- **[V]** Vendor-derived: static disassembly of the vendor programmer firmware HK8bitMCUWriterII 1.2.27b. The manufacturer's MCU/radio manuals do not document this external programming protocol.
- **[T]** Tested on the examined receiver: two matching 2,048-word ROM reads, matching 128-byte EEPROM reads, stock restore and fresh verification. The generic public implementation itself was host-tested and cross-built; it has **not** been exercised on hardware in this branch.
- **[I]** Interpretation, not independently proven.

The examined receiver has 2,048 14-bit program words (4,096 bytes, little-endian 16-bit containers), 128 EEPROM bytes, eight 14-bit config words and a 16-word info row. The info row includes chip-specific trim/calibration. Family IDs `0x3F1A` and `0x3F25` are known; an ID is **not** silicon proof. `0x3F25` uses different vendor routines and is not supported for writes by this tool. The MCU manuals describe 2.2–3.6 V; the bench programmed at about 3.2 V. No high-voltage programming pin was needed [V][T].

## Hardware

The receiver U8/J1 handles local capacitive touch, radio reception and dimming. The rotary remote U10/J2 is a separate transmitter; its backups are not interchangeable with U8's. J1 pad numbering below is from the examined board, not a guaranteed orientation on other revisions.

### Wiring diagrams

| Current receiver power wiring | Historical signal wiring with Pico photo |
| --- | --- |
| [![Current Pico W to receiver J1: four-GPIO power](images/pico-w-j1-current-power.svg)](images/pico-w-j1-current-power.svg) | [![Historical Pico W / remote J2 signal wiring with Pico photo](images/Pico-W-J2-wiring.png)](images/Pico-W-J2-wiring.png) |
| **Current:** lamp receiver J1; GP6–GP9 tied for target power, GP26 sense, GP5 unused. | **Historical:** rotary remote J2 signal fixture; J2-4 says leave open. That instruction is **not current power wiring**. The signal paths are shown for reference only. |

The current diagram labels `GP6/7/8/9` physical pins `9/10/11/12` (breadboard `a9/a10/a11/a12`) tied to `a24/b24/c24/e24`; `d24–g24` is jumpered to `j24/J1-4`. GP26 physical pin 31 senses via the existing 10 kOhm branch `i29–i24`. GP5 is unused/high-Z. The old Pico 3V3 OUT physical pin 36 / `j5→a24` connection is disconnected; do not reconnect it. The historical photo is a remote J2 fixture, not a receiver J1 power diagram.

| Pico W | Connection | Receiver J1 | U8 / function |
| --- | --- | --- | --- |
| GP2, physical pin 4 | 1 kOhm series | J1-1 | Pin 9, PB1/SDA (bidirectional) |
| GP3, physical pin 5 | 1 kOhm series | J1-2 | Pin 8, PB2/SCK (idles low) |
| GP4, physical pin 6 | 1 kOhm series | J1-3 | Pin 6, PB4/MODEL (command framing and pulse) |
| GP6–GP9, physical pins 9–12 tied together | Direct | J1-4 | Pins 12/14, VDD/RFVDD per reported continuity |
| GP26, physical pin 31 | 10 kOhm to target VDD | J1-4 | ADC target-rail sense |
| GND, physical pin 3 | Direct | J1-5 | Pin 2, VSS |

GP5 is unused/high-Z in the final fixture. An early manual fixture used GP5 for rail sensing; that is not the final wiring. The bench analyzer CH0/1/2 monitored SDA/SCK/MODEL, not touch or dimmer output. The target GPIO rail is 3.0–3.6 V; the Pico uses 3.3 V logic. The four power GPIOs are driven at 12 mA and switched in **one register write**; never drive one high while another is low. The receiver measured 18 mA steady and stayed above 3.1 V; keep this GPIO-power method below 20 mA, verify current separately, and do not treat it as a generally rated supply. RP2040's aggregate GPIO limit is 50 mA. Prefer isolated, regulated, current-limited target power if your fixture differs. Never connect Pico 3V3 OUT alongside active GPIO power: it would short when GPIO power is driven low. Prevent backfeed through SDA/SCK/MODEL; they are quiet/low before target power is raised. The ADC senses 3.0–3.6 V as on, below 100 mV as off, and faults outside those ranges during power checks. The tool drives the rail low for 10 ms after discharge to suppress rebound and releases the GPIOs when serial disconnects or `END` is sent. Verify discharge between power sessions.

## Build and run

Requirements: Rust with `thumbv6m-none-eabi`, Python 3, and `pyserial` for host serial. No target or UF2 is supplied with this repository. The firmware is built from generic sources; it does not embed an image. The UF2 is SRAM-only and disappears when the Pico is unplugged.

```text
rustup target add thumbv6m-none-eabi
python -m pip install -r pico/requirements.txt
cargo build --manifest-path pico/Cargo.toml --release --target thumbv6m-none-eabi --bin pico-programmer
python pico/ram_uf2.py pico/target/thumbv6m-none-eabi/release/pico-programmer pico/target/pico-programmer.uf2
```

On Windows, if a GNU Rust host reports `dlltool.exe` missing, use an installed MSVC Rust host and target instead:

```text
cargo +stable-x86_64-pc-windows-msvc build --manifest-path pico/Cargo.toml --release --target thumbv6m-none-eabi --bin pico-programmer
```

Unplug USB, hold **BOOTSEL**, plug USB in, release it, and copy `pico/target/pico-programmer.uf2` to `RPI-RP2`. The Pico restarts as USB CDC serial (firmware VID/PID `1209:0001`, serial `WL2610-PICO`). The host currently auto-detects `2E8A:000A`, so pass `--port COM5` (or the equivalent device name on another OS) explicitly. Wait for `READY`. The public firmware's SRAM state is lost on unplug/reset; re-upload backups and inputs before arming again. Do not confuse a UF2 that embeds private data with this generic UF2; never publish a private UF2.

### Read, backup and verify

Use an external directory, not a repository path, for all backups, images and logs. The examples are generic; replace them with your own paths. The host reads ID, config, info, ROM and EEPROM twice in separate Pico-controlled power sessions. ROM is read descending and ascending by **explicit address**, not sequentially; the host compares by address and will not save a backup if any pass disagrees. It writes `id.bin`, `config.bin`, `info.bin`, `rom.bin`, `eeprom.bin`; a ROM-only `.bin` is **not** a complete backup. It prints SHA-256 for each file and does not publish or hardcode the hashes.

```text
python pico/programmer.py --port COM5 read --output ../private-backup
python pico/programmer.py --port COM5 verify --backup ../private-backup
```

Keep the backup private and label it with the exact board/chip and date outside Git. Config is read without a trim parameter initially; if it is blank, supply that same chip's previously saved trim explicitly as `--trim XXXX` (hex, `config[2] & 0x1E00`). The tool does not copy trim between chips. EEPROM requires eight skips; an earlier four-skip read returned a four-byte offset artifact. The corrected EEPROM reads agreed. The stock receiver's pairing record is at logical offsets 0–3; do not shift a backup by four or publish its values. The ID alone does not prove silicon or authorize a write.

### Observed read protection

The reader classified config word 7, bit 1 as a read-protection indicator for the remote: normal remote ROM access was gated on that bit, while ambiguous config (all zeros/all ones or invalid 14-bit words) was never classified as unlocked. The examined receiver had the bit **set**, yet explicit-address ROM reads, EEPROM reads and info reads worked; stock restore and fresh readback also worked there. The generic reader reports `PROTECTION SET`, `CLEAR` or `UNKNOWN` from readable config, but does not treat the bit as a universal lock or proof of a bypass. It does not infer the same behavior on another chip, the `0x3F25` variant or a different revision. If a read is ambiguous or disagrees across fresh passes, stop and diagnose rather than assuming an unlock state. The behavior is an observed fact, not a security or portability guarantee.

### Restore and explicit writes

Every write/erase command requires a complete typed arm token and a complete private baseline backup. The host uploads baseline data plus an input hash from the user-provided ROM backup/image; the Pico validates its RAM copy before arming. Preflight checks ID and config/info/ROM/EEPROM against the baseline and stops on mismatches; it does not automatically retry an erase. The host does not automatically arm if verification fails. A separate Pico power session is used for each region, including info (`0D`). The command reports pulse count, min/max rail and step. Stop on any `STOP`; do not assume a log error is a target failure or a target success.

```text
python pico/programmer.py --port COM5 restore --backup ../private-backup --arm ARM-RESTORE
python pico/programmer.py --port COM5 restore --backup ../private-backup --image ../private-image.bin --expect-hash <sha256-of-your-image> --arm ARM-RESTORE
python pico/programmer.py --port COM5 erase-rom --backup ../private-backup --arm ARM-ERASE-ROM --allow-rom-erase-with-config
python pico/programmer.py --port COM5 info-recover --backup ../private-backup --arm ARM-INFO-RECOVER --allow-blank info
python pico/programmer.py --port COM5 eeprom-write --backup ../private-backup --eeprom ../private-eeprom.bin --arm ARM-EEPROM-WRITE
```

The `restore` command defaults to the baseline ROM/config/info/EEPROM, or accepts external `--image`, `--config`, `--info` and `--eeprom` paths. Images are exactly 4,096 bytes, config 16 bytes, info 32 bytes and EEPROM 128 bytes. ROM/config/info are little-endian 14-bit words; EEPROM is raw bytes. Changed config/info must retain the same target trim. `--expect-hash` checks a user-supplied ROM hash; it has no default. Recovery flags are opt-in: repeat `--allow-blank config`, `--allow-blank info`, `--allow-blank rom` or `--allow-blank eeprom` only when that specific preflight blank is expected. The `--allow-rom-erase-with-config` flag is separate and explicitly acknowledges the untested path. Generic `restore` normally erases the config/info page before ROM if config is still present, then writes info twice and verifies it; this takes the tested config-blank path and preserves the target's own backup. It leaves EEPROM untouched when it already matches; if it differs, it erases/writes and verifies it.

| Job | Typed arm | Behavior |
| --- | --- | --- |
| `restore` | `ARM-RESTORE` | Preflight, optional page erase/info recovery, ROM erase if nonblank, config/ROM write, EEPROM only if changed, fresh all-region verify |
| `erase-rom` | `ARM-ERASE-ROM` | ROM erase only; refuses config present unless explicitly allowed |
| `erase-page` | `ARM-ERASE-PAGE` | Config/info page erase; does not erase ROM |
| `erase-eeprom` | `ARM-ERASE-EEPROM` | EEPROM erase only |
| `info-recover` | `ARM-INFO-RECOVER` | Write saved info twice, verify; refuses nonblank differing info |
| `config-only` | `ARM-CONFIG-ONLY` | Write config when config is blank; does not write ROM |
| `eeprom-write` | `ARM-EEPROM-WRITE` | Explicit EEPROM erase/write/verify |
| `eeprom-recover` | `ARM-EEPROM-RECOVER` | Write/verify without erase only if no bit must change 0→1 |

If a command stops, leave the target alone until the cause is understood. The Pico's serial `STOP` reports the failed check; the public host does not emit private comparison values in a repository. Keep optional `--log ../private-programmer.log` outside Git. Use a fresh `verify --backup ...` after a restore, preferably from a fresh Pico/PC session as well. If a pulse's serial log is damaged, do not infer a failed target write from it: target `DONE` and independent fresh verification are the evidence; discard damaged logs and repeat **read-only** verification. Never automatically retry an erase.

## Protocol

This is **not** standard I2C. The pins are named SDA/SCK but MODEL frames commands and programming pulses. Commands are MSB-first: SDA low, MODEL high, eight bits, MODEL low. Address `0B` followed by 11 bits (MODEL low); write data `05` followed by 14 bits; read `09`, release SDA, clock 14 bits and sample about 4 us after SCK falls. SDA is set while SCK is low; 3 us per phase worked. A weak data pull-up is enabled during reads. For every pulse disable interrupts from first edge to last. Never cut power during the 4,000 us erase wait.

| Command | Use |
| --- | --- |
| `00` | Follows increments and mode changes |
| `01` | Applies the word loaded by `05` as trim |
| `03` | Selects chip ID |
| `05` | Loads a 14-bit word |
| `06` | Increments address |
| `07` | Read mode |
| `09` | Reads a word |
| `0B` | Sets address |
| `0C` | Before `0E`: whole selected array rather than one page (meaning [I]) |
| `0D` | Selects info row |
| `0E` | Arms erase |
| `0F` | Ends operation / resets state |

`INC` means `06` plus an extra SCK pulse; `SKIP8` means exactly eight `(06,00)` pairs. `LOAD_TRIM` sends `05`, `(~trim & 0x3FFF)` as 14 bits, `01`. Trim is `config[2] & 0x1E00` and must equal `config[7] & 0x1E00`; it differs per chip. Save it before any erase; never copy it between chips.

```text
ENTER_FLASH   power on, wait 125 us
              60 x (MODEL high, key 0906050F, MODEL low, 10 us)
              0F, 0B+0, wait 1000 us
ENTER_EEPROM  power on, wait 125 us
              20 x (MODEL high, key 090F0506 + 4 zero bits, MODEL low, 10 us)
              0B+0, 0F

ID            ENTER_FLASH, 03, read
CONFIG        ENTER_FLASH, 07, 00, 8 x (read, 06, 00)
ROM word      07, 8 x 06, 0F, 07, 0B+address, 07, read
INFO          ENTER_FLASH, LOAD_TRIM, 0D, 07, 00, SKIP8, 07, 0B+0
              8 x (07, 0F, INC), 0B+0x68, 16 x (07, read, 0F, INC)
EEPROM        ENTER_EEPROM, LOAD_TRIM, SKIP8, 0B+0, 07, 00
              128 x (read, INC, 00)
```

Config can be read without trim to discover it the first time. Load trim before ROM if config may be blank. ROM explicit addressing was reliable; sequential ROM address advancement was not. Info (`0D`) gets its own power session; the vendor tool powers off after using it.

### Two distinct flash erases

```text
CONFIG/INFO PAGE  ENTER_FLASH, LOAD_TRIM, 0B+0, 0E, wait 10 us
                  MODEL high, SDA high, wait 10 us
                  SDA low, MODEL low, wait 4000 us, 0F, 00
ROM               ENTER_FLASH, LOAD_TRIM, 0B+0, SKIP8, 0B+0
                  0C, 0E, wait 10 us
                  MODEL high, SDA high, wait 10 us
                  SDA low, MODEL low, wait 4000 us, 0F, 00
```

The page erase **without `0C`** clears config and info (including trim), not ROM. The ROM erase **with `0C` and eight skips** clears all program words and leaves the info row alone [T]. Older scratch labels called the page erase “main erase”; that was incorrect. Erased flash reads `0000`; erased EEPROM reads `FF`.

### Writes and recovery

```text
PROGRAM       05, 14 data bits, SDA low
              MODEL high, SDA high, wait 5 us
              SDA low, MODEL low, wait 2 us
              MODEL high, SDA high, wait 5 us
              MODEL low, wait 25 us (EEPROM: 15 us), SDA low, wait 2 us
INFO          ENTER_FLASH, LOAD_TRIM, 0B+0, 0D, 00, SKIP8, 0B+0
              8 x (0F, 00, INC, 00), 0B+0x68
              16 x (PROGRAM, 0F, 00, INC, 00); do twice, then verify
CONFIG/ROM    ENTER_FLASH, LOAD_TRIM (no address command)
              8 config words: PROGRAM, 06, 00
              2048 ROM words: nonzero PROGRAM twice, INC, 00; zero 05, INC, 00
              0B+0x7FF, 05, PROGRAM last word twice
EEPROM ERASE  ENTER_EEPROM, LOAD_TRIM, SKIP8, 0B+0, ERASE with 0C
EEPROM WRITE  ENTER_EEPROM, LOAD_TRIM, SKIP8, 0B+0
              128 x (PROGRAM byte, INC, 00)
```

The info row is 16 words; use the saved row from **this chip**, never copy it from another. The vendor temporarily stores trim at ROM word `0x780` while info is blank after ROM erase [V]; the Pico instead holds trim in RAM. The programming interface still worked with config and program blank [T].

Recovery table:

| State | Action |
| --- | --- |
| Stopped before any pulse | Nothing changed; diagnose the failure |
| Info blank | Write saved info twice and verify [T] |
| Config blank, ROM intact | Config-only write (built; not needed in stock restore) |
| Config blank, ROM blank | Write config and ROM [T] |
| ROM/config partly written | Page erase, restore info, ROM erase, write again; not tested as one recovery |

## Observed stock restore and limits

On the examined receiver, 20/20 automatic power cycles reported the expected ID/config/info; full ROM, config, info and EEPROM were read. EEPROM erase/write-back/verify, page erase and info write/verify, then ROM erase and stock config/ROM write were observed. The info restore used 32 pulses (two 16-word passes). The stock finisher reached step 5 complete; ROM was blank after erase; final config, all 2,048 ROM words, info and EEPROM verified in fresh power sessions. The stock restore's serial pulse log had corruption, but target `DONE` and fresh readback were observed; a bad log is not proof of failed writes. The final stock restoration did not modify the rotary remote.

Not proven: any image other than stock; normal lamp operation after reprogramming (not yet reported); writing any chip other than this receiver; ROM erase with config still present; exact pulse widths at the chip (the write runs were not analyzer-captured); long-term retention or temperatures outside room temperature; why one preflight failed then passed minutes later; physical routing, polarity, timing or load for touch/dimmer. Simulation selected TK3/PB3 (pin 7) as a touch candidate, PA3 (pin 11) as modeled output and PB0 (pin 10) as possible sync; these are not J1 programming signals and are not hardware proof. MeshStar WL2610G v1.2 pp. 8–10 and MCU Core v1.4 §8 cover pin/clock options, not an external programmer specification.

## Host tests

```text
cargo test --manifest-path pico/Cargo.toml --lib
python -m unittest discover -s pico -p "test_*.py"
```

The tests use synthetic data only. The Rust tests exercise command framing, distinct page/ROM erases, EEPROM skip count, program waits, trim/protection, hash, CRC, upload offsets, preflight and recovery ordering. The Python tests exercise CRC/framing, backup overwrite protection, 14-bit validation and SRAM UF2 structure. They do not replace hardware capture or verification.

Public files never include raw ROM/EEPROM, pairing IDs, chip-specific trim/config, hashes from real backups, private UF2s, raw logs, captures or private paths. The root `.gitignore` excludes common backup/capture formats; it is not a substitute for checking `git diff --cached`.
