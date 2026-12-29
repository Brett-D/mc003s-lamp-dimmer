# Unified Pico W programmer / reader

This is the public unified source for the `3F1A` receiver variant. It combines read/status, explicit ROM addressing, ROM-word and full-image programming, EEPROM read/write/erase/verify, separate config/info/ROM erase operations, and stock rollback. The canonical public build runs from **Pico SRAM**. `BOOTSEL` loads the Pico only; it does not erase or program U8. The package is not a hardware-validated recovery artifact and is not ready for hardware writes without separate authorization and verification. No real ROM/EEPROM, pairing data, private hashes or paths are included.

See the [agent runbook](../AGENTS.md), [current J1 wiring](../images/pico-w-j1-current-power.svg), and [historical J2 photo](../images/Pico-W-J2-wiring.png).

## Public-safe build

Use an external, private backup directory containing `rom.bin` (4,096 bytes), `config.bin` (16 bytes), `info.bin` (32 bytes), and `eeprom.bin` (128 bytes). Config and info must be 14-bit little-endian words and agree on trim. `BACKUP_DIR` embeds this unit's backup in a **private** UF2 for rollback; never publish that UF2. Without `BACKUP_DIR`, the build uses synthetic baseline values and refuses target writes. A synthetic selected image is for host tests/build checks only and must not be flashed to U8.

```text
python -m pip install -r pico/unified/requirements.txt
rustup target add thumbv6m-none-eabi
python pico/unified/build_writer.py --source <PRIVATE_SELECTED_IMAGE> --sha <EXACT_SELECTED_SHA256> --backup <PRIVATE_BACKUP_DIR> --out <PRIVATE_OUTPUT_UF2>
```

The build helper uses the Windows MSVC Rust toolchain; the equivalent Cargo command is:

```text
cargo +stable-x86_64-pc-windows-msvc build --manifest-path pico/unified/Cargo.toml --offline --release --features unified --target thumbv6m-none-eabi
```

Set `SELECTED_SOURCE` to the external image and `SELECTED_SHA` to its exact 64-digit hash before running Cargo. Set `BACKUP_DIR` to the private backup directory for a real build. Package an SRAM UF2 (no `--flash`):

```text
python pico/unified/ram_uf2.py <PRIVATE_OUTPUT_UF2> pico/unified/target/thumbv6m-none-eabi/release/wl2610-id
python pico/unified/validate_uf2.py --sram <PRIVATE_OUTPUT_UF2>
```

Wait for `READY`; it reports the embedded selected-image SHA-256 and firmware source hash. The host checks the hash before arming. The firmware and host use USB VID/PID `1209:0001`, serial `J2ID01`. Do not assume the generic older host or a different UF2 is interchangeable with this one.

## Host commands

```text
python pico/unified/collect_selected_rom.py --status
python pico/unified/collect_selected_rom.py --read Q
python pico/unified/collect_selected_rom.py --read G --rom-out <PRIVATE_ROM_OUT>
python pico/unified/collect_selected_rom.py --read E --eeprom-out <PRIVATE_EEPROM_OUT>
python pico/unified/collect_selected_rom.py --command "ADDR 0123"
python pico/unified/collect_selected_rom.py --command "ROM-READ 0123"
python pico/unified/collect_selected_rom.py --command "CONFIG-READ"
python pico/unified/collect_selected_rom.py --command "INFO-READ"
python pico/unified/collect_selected_rom.py --command "EEPROM-READ" --eeprom-out <PRIVATE_EEPROM_OUT>
python pico/unified/collect_selected_rom.py --validate --source <PRIVATE_SELECTED_IMAGE> --sha <EXACT_SELECTED_SHA256> --eeprom <PRIVATE_EEPROM_BACKUP>
python pico/unified/collect_selected_rom.py --write --source <PRIVATE_SELECTED_IMAGE> --sha <EXACT_SELECTED_SHA256> --stock <PRIVATE_STOCK_BACKUP> --eeprom <PRIVATE_EEPROM_BACKUP>
python pico/unified/collect_selected_rom.py --command "ARM-STOCK-ROLLBACK" --source <PRIVATE_STOCK_BACKUP> --sha <EXACT_STOCK_SHA256> --selected-sha <EXACT_LOADED_SELECTED_SHA256> --eeprom <PRIVATE_EEPROM_BACKUP>
```

Read-only tokens: `S` rail (hex mV), `Q` quick ID/config/info/EEPROM, `G` 20 cycles plus full ROM, `I` ID, `C` config, `L` info, `E` EEPROM, `R` full ROM and `X` reset. `ADDR hhhh` selects an explicit 11-bit word address; `ROM-READ hhhh` reads a 14-bit word at that address. `CONFIG-READ`, `INFO-READ` and `EEPROM-READ` are explicit aliases. No write token is sent by read/status commands. The host waits for complete, verified job evidence after rollback and never overwrites an existing capture file.

`Q RAIL <index> <before> <on> <after>` reports each read power session in hex mV, including failed sessions when available (`FFFF` means no value). The quick path combines ID/config in its first session and emits `Q BACKUP` separately from EEPROM format validity. Other read modes emit `READ RAIL` with the same fields. The reader accepts config word 1 bit 0 either set or clear; destructive preflight still requires exact config. This is a diagnostic tolerance, not permission to write.

Explicit destructive tokens: `ARM-SELECTED-ROM` (full selected image), `ARM-STOCK-ROLLBACK`, `ARM-ROM-WORD hhhh wwww` (address must be `0000–07FF`, word `0000–3FFF`; current bits must be a subset of the new word), `ARM-ROM-ERASE`, `ARM-CONFIG-ERASE` (config/info page), `ARM-CONFIG-WRITE`, `ARM-INFO-WRITE`, `ARM-EEPROM-ERASE`, `ARM-EEPROM-WRITE`. For explicit ARM commands use `--command "<TOKEN>"` plus `--source`, `--sha` and `--eeprom` as shown above. EEPROM write restores the exact raw backup embedded at build time; it is not an arbitrary byte upload at runtime. A word write is not a full-image replacement. `--from-sha <EXACT_TRUSTED_PRIOR_SHA256>` permits an additional explicitly trusted current ROM hash; unknown ROM stops.

The generic public code validates 14-bit data and exact SHA but does not enforce a particular lamp firmware layout. Review the selected image independently before authorizing writes. Full selected-ROM programming preserves an intact config/info row and EEPROM, and only restores config/info if post-erase readback shows a recoverable blank/subset state. EEPROM mismatch aborts. If config/info/EEPROM must remain entirely untouched, review the command and preflight first; a config/info page erase or an explicit restoration command is distinct from ROM erase. The full stock rollback uses the same unit's backup and exact stock hash; it is not an automatic fallback.

## Host checks

```text
rustc --edition 2021 --test pico/unified/host.rs -o pico/unified/target/host-tests.exe
pico/unified/target/host-tests.exe
python -m unittest discover -s pico/unified -p "test_*.py"
```

Create `pico/unified/target` first if absent; on non-Windows use an output filename appropriate to the host. Tests generate synthetic images in memory or temporary paths; no raw target data is committed. The public firmware is host-tested and cross-built, but is not hardware-validated; never retry an erase after `STOP`. The current public default is SRAM, not Pico flash; `--flash` in the packaging script is not used by this public workflow. When packaging a separately linked persistent Pico-flash ELF, the UF2 header must set `0x2000` (family-ID-present) for **both** SRAM and flash blocks; the RP2040 family ID is `0xe48bff56`. This is Pico flash, never U8 flash. The v1.0.4 decoder accepts full LF/CR frames and releases target GPIO power at job exit; readback validates receiver ID and indexed ROM hashes, rejecting all-high reads. The reader owns SDA/SCK/MODEL low before VDD and before key entry, reports `READ ENTRY` diagnostics, and keeps power-to-entry code in SRAM. Physical all-high behavior remains unconfirmed.

v1.0.5 adds an optional `I`-only key diagnostic. `READ KEY` reports samples, expected mask, observed mask and XOR. A full match is `0F3D 0000 0000 0000`; the first mismatch stops entry. It samples Pico-side pads (SDA=1, SCK=2, MODEL=4) without extra clock edges or write-path instrumentation. Compare both sides of each series resistor and VDD only on an isolated fixture with verified common ground; a digital VDD trace shows threshold crossings only. This is offline-validated, not a physical reliability claim.

For persistent flash experiments only, timing-critical GPIO/entry/read functions are placed in executable SRAM (`.data`, initialized from flash) with inlining disabled. The public linker still defaults to SRAM; set `PICO_PERSISTENT_FLASH=1` for the optional flash linker configuration and package with `--flash`. `python pico/unified/validate_uf2.py <PERSISTENT_UF2> --elf <PERSISTENT_ELF>` checks the 21 timing functions and their flash load segment; it is not a hardware timing guarantee.
