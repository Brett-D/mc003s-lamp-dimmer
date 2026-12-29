# Pico W / U8 agent runbook

This is the public-safe operational checklist for the examined lamp receiver, a WL2610G-compatible target reporting family ID `3F1A`. [Pico guide](README.md) · [Current J1 wiring diagram](images/pico-w-j1-current-power.svg) · [Historical J2 photo](images/Pico-W-J2-wiring.png) · [Repository instructions](../AGENTS.md). The current diagram is for receiver J1; the historical photo is for rotary-remote J2. Its `J2-4 leave open` note is **not** current receiver power wiring.

The separate [USBROM/2 v2 programmer and agent guide](usb/AGENTS.md) adds selected-image upload over USB. It does not replace the pinned v1 artifacts. Its CHECK mode is an unarmable transport test; never install synthetic firmware or use sample data for a real chip.

## Feature checklist

| Feature | Public coverage / boundary |
| --- | --- |
| ID, config, info, trim | Read ID/config/info; config-derived trim can be supplied explicitly for recovery |
| Explicit ROM addressing | The [unified host](unified/README.md) exposes `ADDR hhhh`, `ROM-READ hhhh` and `ARM-ROM-WORD hhhh wwww`; protocol uses `0B` plus an 11-bit address |
| ROM image / ROM-only writing | The unified job preserves intact config/info while programming ROM; it restores only if post-erase readback permits. The older generic `restore` still combines config+ROM writes and is not strict ROM-only |
| EEPROM | Raw 128-byte read and write/verify operations exist; keep all data private and do not shift offsets |
| Backup / rollback | Complete ID/config/info/ROM/EEPROM backup and stock rollback are documented; a ROM-only backup is incomplete |
| Erase | Config/info page, ROM and EEPROM have distinct operations; stop after mismatch and do not auto-retry |

## 1. Decide what is being programmed

| Operation | Changes | What it does not do |
| --- | --- | --- |
| Pico BOOTSEL / UF2 | Loads the generic programmer into **Pico SRAM** | Does not erase or flash U8; unplug/reset loses Pico SRAM state |
| U8 read / diagnostic | Reads target regions or rail; no target erase/write | Does not authorize any later write |
| U8 write / erase | Requires explicit user authorization, backup, expected hash and typed arm | Never implicit after BOOTSEL, `READY`, a diagnostic or a prior `STOP` |

BOOTSEL: unplug Pico USB, hold BOOTSEL, plug in, release and copy the generic UF2 to `RPI-RP2`. Wait for the Pico's USB serial `READY`. The Pico serial state is separate from U8 flash. The public firmware runs in Pico SRAM and contains no private target image. For the generic public tool, pass `--port <PICO_SERIAL_PORT>` explicitly: its firmware advertises VID/PID `1209:0001`, while host auto-detection currently looks for `2E8A:000A`. Do not infer success from boot or serial connection alone.

The intended workflow is one canonical unified public Pico firmware for reading and writing, selected explicitly by its known build and version. Use [the unified source and host guide](unified/README.md); do not mix a diagnostic UF2 with a writer UF2 or carry assumptions between them. The public generic writer and the legacy read-only diagnostic are distinct. The old `S`/`G` troubleshooting below is only for that diagnostic build.

## 2. Wiring and electrical safety

Mains and USB must never coexist. Disconnect mains, safely discharge stored energy and isolate the receiver logic board from the mains stage before attaching a Pico, PC or analyzer. Do not probe energized mains. Verify header orientation and continuity on each board; do not infer J1 from J2.

| Pico W | Connection | Receiver J1 / U8 |
| --- | --- | --- |
| GP2, physical pin 4 | 1 kOhm series | J1-1 to U8 pin 9, SDA / PB1 |
| GP3, physical pin 5 | 1 kOhm series | J1-2 to U8 pin 8, SCK / PB2 |
| GP4, physical pin 6 | 1 kOhm series | J1-3 to U8 pin 6, MODEL / PB4 |
| GP6–GP9, physical pins 9–12 | Tie all four together; direct to target power | J1-4 to U8 pins 12/14, VDD / RFVDD |
| GP26, physical pin 31 | 10 kOhm branch to VDD sense; not a supply | J1-4 |
| GND, physical pin 3 | Direct | J1-5 to U8 pin 2, VSS |
| GP5 | Unused / high-Z | No connection |
| 3V3 OUT, physical pin 36 | **Disconnected** | Never connect alongside active GPIO power |

Breadboard fixture: GP6/7/8/9 at `a9/a10/a11/a12` tie to `a24/b24/c24/e24`; `d24–g24` is jumpered to `j24/J1-4`. GP26 senses via the existing 10 kOhm `i29–i24` branch. The old `j5→a24` jumper from Pico 3V3 OUT pin 36 is disconnected. GP6–GP9 are switched together in one register write at 12 mA drive strength; do not drive one high while another is low. The examined target drew 18 mA and stayed above 3.1 V; keep this GPIO method below 20 mA and verify current. Prefer isolated, regulated, current-limited target power if the fixture differs. Keep SDA/SCK/MODEL low or high-Z before powering; avoid backfeed. The ADC treats 3.0–3.6 V as on and below 100 mV as off; discharge must remain below 100 mV after a 10 ms hold. Never cut target power during an erase wait.

## 3. Read-only first; preserve the original

Use an external, explicitly chosen backup directory; placeholders below are not real paths. A ROM-only file is **not** a backup. Capture ID, config (8 14-bit words), info (16 14-bit words, including chip-specific trim), ROM (2,048 14-bit words, 4,096 bytes little-endian in 16-bit containers) and raw EEPROM (128 bytes) in separate power sessions. Require two matching reads by region; use explicit ROM addresses, descending then ascending, and compare by address. Keep a separate, untouched copy of the original backup and record the selected image hash privately.

```text
python pico/programmer.py --port <PICO_SERIAL_PORT> read --output <PRIVATE_BACKUP_DIR>
python pico/programmer.py --port <PICO_SERIAL_PORT> verify --backup <PRIVATE_BACKUP_DIR>
```

Trim is `config[2] & 0x1E00`, must equal `config[7] & 0x1E00`, and differs per chip. If config is blank, use only this same chip's saved trim (`--trim <SAVED_TRIM_HEX>`); never copy it between chips. Info recovery and ROM read may need saved trim. EEPROM needs eight `(06,00)` skips; a four-skip read returned an apparent four-byte shift. Do not shift a backup or publish pairing bytes. The examined stock receiver's logical pairing offsets are 0–3; this is not authorization to expose them.

## 4. Explicit write mode and abort rules

Do not assume the older generic public writer is strict ROM-only. Its `restore` can page-erase config/info and always invokes a config+ROM writer; `--allow-rom-erase-with-config` bypasses the default page erase but still writes config and that erase path is untested. Its `erase-rom` only erases; `config-only` requires blank config and only writes config. The [unified programmer](unified/README.md) is now published and has a dedicated ROM-only cursor that preserves intact config/info; it restores them only when post-erase readback permits. It is not hardware-validated in this public branch. Do not substitute the older `restore` for that mode or run an erase to “see what happens.”

For an explicitly authorized, supported generic restore, supply the selected file and exact hash; do not use a default hash. A 4,096-byte selected ROM must contain 14-bit values in little-endian 16-bit containers. `--expect-hash` is currently optional in the public CLI: require it yourself for a selected image, not merely an internal upload checksum.

```text
python pico/programmer.py --port <PICO_SERIAL_PORT> restore --backup <PRIVATE_BACKUP_DIR> --image <PRIVATE_SELECTED_IMAGE> --expect-hash <EXACT_SHA256_OF_SELECTED_IMAGE> --arm ARM-RESTORE
```

The Pico recomputes SHA-256 for the uploaded image and compares to the supplied hash. Preflight compares target ID/config/info/ROM/EEPROM to the baseline and aborts on mismatches; blank-region exceptions are explicit opt-ins, not defaults. The exact typed arm is required; `READY` and `BOOTSEL` never arm it. Other public arm tokens include `ARM-ERASE-ROM`, `ARM-ERASE-PAGE`, `ARM-ERASE-EEPROM`, `ARM-INFO-RECOVER`, `ARM-CONFIG-ONLY`, `ARM-EEPROM-WRITE`, and `ARM-EEPROM-RECOVER`. Do not send a write command merely to investigate a failure.

After any `STOP`, halt: no automatic retry of an erase, no resending an arm, and no treating a host serial timeout as proof of either success or failure. The public host rejects a failed read/serial frame. Diagnose power, rail discharge, target ID, and backup mismatches; verify read-only from a fresh session before deciding whether to continue. A damaged pulse log does not itself establish write failure; use target `DONE` and fresh independent verification. The generic writer's public host tests and cross-build are not hardware validation; the earlier stock restore was separate private-source hardware evidence, not proof that this public build or another image works.

## 5. Erase distinctions and rollback

| Operation | Sequence after `ENTER_FLASH` / `LOAD_TRIM` | Effect |
| --- | --- | --- |
| Config/info page erase | `0B+0`, `0E` (no `0C`), 10 us; pulse; 4,000 us; `0F,00` | Clears config and info **including trim**; leaves ROM alone |
| ROM erase | `0B+0`, 8 x `(06,00)`, `0B+0`, `0C,0E`, 10 us; pulse; 4,000 us; `0F,00` | Clears all program words; info survives |
| EEPROM erase | `ENTER_EEPROM`, `LOAD_TRIM`, 8 x `(06,00)`, `0B+0`, `0C,0E`; pulse and wait | Clears EEPROM to `FF`; separate from flash erases |

Erased flash reads `0000`; erased EEPROM reads `FF`. A page erase is not a ROM erase; the older scratch label “main erase” was misleading. A pulse is MODEL high, SDA high for 10 us, then SDA low and MODEL low; SCK stays low. Never cut power during the 4,000 us wait.

Rollback is not automatic: preserve the original private backup, inspect the last completed phase, and only after the cause is understood perform an explicitly authorized recovery.

| Observed state | Recovery / limits |
| --- | --- |
| Stopped before a pulse | Nothing changed; diagnose and re-read |
| Info blank | Restore saved info twice, verify it; observed on the examined stock receiver |
| Config blank, ROM intact | Config-only write (built; not needed in stock restore) |
| Config blank, ROM blank | Config and ROM restore; observed on the examined stock receiver |
| ROM/config partially written | Page erase, restore info, ROM erase, write again; untested as a combined recovery |

For rollback to stock, use that same unit's original backup and selected-image hash, not another chip's config/info/trim/EEPROM. Preserve or restore config/trim/info/raw EEPROM exactly; never derive them from a new ROM. The public CLI's `verify --backup` compares **stock** ROM, so it is not candidate-aware: for a modified image, require independent fresh ROM verification against that selected image (and separately verify config/info/EEPROM against the original backup). The generic restore's final verification compares the desired in-memory image; a separate fresh Pico/host power session is still recommended. Verify config, all 2,048 ROM words, info and EEPROM; a partial or copied file is not a fresh verification.

## Legacy diagnostic reader and ID failures

This section refers to the **old read-only diagnostic reader**, not the generic public CLI. Its `S` prints `RAIL MV` in **hexadecimal** (for example `0C76` is 3,190 mV); `G` starts only if the rail is below 100 mV. The diagnostic reader enables a pull-down. `G` can cycle target power and read; it is not an erase/write command.

Known pitfall: after `STOP`, `G` may refuse to rearm because the old reader leaves `op = Some(PowerCycles)`; it does not clear it when done. Reload/reset the **Pico reader** (or reload its UF2) before another `G`; the failure is not evidence of a U8 fault and does not require U8 erasure. After reload, wait for `READY` and check `S`/rail again before starting another diagnostic. Do not automatically resend `G`.

The [unified reader](unified/README.md) reports `Q RAIL <index> <before> <on> <after>` for each quick-read power session (hex mV; `FFFF` means unavailable), and `Q BACKUP` separately from EEPROM format validity. It tolerates config word 1 bit 0 either set or clear in read-only mode; destructive preflight still requires exact config.

`3F1A` is the expected family ID for this receiver; `3FFF` is **not a valid ID** and often means SDA is high/floating, not proof the chip is damaged. A good target rail, for example 3,190 mV, can coexist with a failed ID. Check SDA wiring and continuity, Pico GND, power-off/discharge, SCK/MODEL, pull-down, and the unlock timing (125 us after power-on); use a fresh power session and do not interpret `3FFF` as permission to erase or write. `3F25` is a known different family ID; this tool does not support it for writes. Family IDs do not prove silicon identity.

## Public-safe boundaries

Never commit raw ROM/EEPROM, pairing IDs, config/trim/info values from a real chip, device-specific hashes, private UF2s, captures or private paths. Use generic placeholders in commands and docs. The public runbook does not include the modified lamp firmware candidate.
