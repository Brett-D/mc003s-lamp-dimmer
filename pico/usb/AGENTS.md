# USBROM/2 programmer: agent guidance

This directory is a synthetic source reference. Keep tests offline. Never install its
synthetic firmware or use sample files as recovery data. Do not enumerate devices,
open a real serial port, cycle power, or issue programming commands as part of tests.
Do not publish captures, private profiles, device fingerprints, local paths, generated
fixtures, logs, binaries, traces or UF2 files. Inspect the staged diff before pushing.

## Offline checks (PowerShell, from this directory)

Use stable Rust with the `thumbv6m-none-eabi` target, Python 3, pyserial and pyelftools.
For a fresh environment cache dependencies first with `cargo fetch --locked`. The
Windows packaging wrapper uses the stable MSVC toolchain. It does not install a UF2.

```powershell
python -B synthetic.py
$env:SELECTED_SOURCE = (Resolve-Path .\synthetic-target.bin).Path
$env:SELECTED_SHA = (Get-FileHash $env:SELECTED_SOURCE).Hash
$env:CURRENT_A = (Resolve-Path .\synthetic-a.bin).Path
$env:CURRENT_B = (Resolve-Path .\synthetic-b.bin).Path
Remove-Item Env:\CURRENT_ROM,Env:\SELECTED_FROM_SHA -ErrorAction SilentlyContinue
rustc --edition 2021 --test host.rs -o host-tests.exe -A warnings
.\host-tests.exe --include-ignored
python -B test_selected.py -q
python -B collect_selected_rom.py --validate --source $env:SELECTED_SOURCE --sha $env:SELECTED_SHA
python -B build_writer.py
```

The environment pins above are fixtures for host tests only. No selected image
or prior pin is built into the persistent programmer. For a portable compile-only
check use `cargo build --locked --offline --release --features unified --target thumbv6m-none-eabi`.

## Invariants

- The USB upload and CHECK paths must never power a target. Keep CHECK unarmable.
  Require exact ACKs, 4096 bytes, 14-bit words, CRC, SHA-256 and layout checks.
  Discard staging after timeout, reset, disconnect, malformed input or one ARM.
- Require an explicit, separate full-line ARM matching the mode, target hash,
  prior hash and transaction tag. Do not add retries, implicit rollback or weaker
  preflights. The two independent prior reads must match the exact operator pin.
- Preserve raw EEPROM offsets and pairing. Neither ROM path issues EEPROM pulses.
  Verify ROM/config/info/trim and EEPROM separately; never accept a generic DONE
  or incomplete pulse evidence. Keep diagnostics read-only and release target power.
- Preserve the shared sequence logic. For timing changes independently compare
  decoded signals against a trusted reference generated before the change. Do not
  check private traces into Git. Mocked transport and static UF2 checks are not
  physical hardware validation or mains safety approval.
