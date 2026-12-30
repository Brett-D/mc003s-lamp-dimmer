# USBROM/2 v2.1.0 - synthetic Pico programmer reference

This source-only package uses generated synthetic data. Never install a synthetic build on hardware. No private stock image, selected image, EEPROM, device pins or physical programming approval is distributed. See AGENTS.md for offline checks.

This directory is the public USBROM/2 source reference; it does not replace the older pinned v1 writer. The parent [Pico guide](../README.md) and [agent runbook](../AGENTS.md) remain available.

The following protocol notes describe a separately provisioned private tool. Never publish a provisioned build, logs, or device captures. No selected candidate is
compiled into the firmware. Do not connect USB equipment to a lamp connected to mains.
Use only a verified, isolated, discharged low-voltage fixture. A programming STOP is not
permission to retry or restore anything.

## Build once, select by USB

From this directory, `python -B build_writer.py` builds `unified-pico-usb-v2.1.0.uf2` using
the locked offline Cargo dependencies, thumbv6m-none-eabi and pyelftools. It does not
access USB. The Pico needs a one-time install of this new firmware after approval.
Changing candidate images then requires neither BOOTSEL nor rebuilding the UF2.
The live v1 tool does not support this protocol. The host checks the v2 READY header
and the stock SHA-256 before transferring an image.

```text
python -B collect_selected_rom.py --validate --source <candidate.bin> --sha <candidate-sha>
python -B collect_selected_rom.py --upload --source <candidate.bin> --sha <candidate-sha> --log <upload.log>
```

`--validate` is entirely offline. `--upload` is a USB-only transport test: the Pico
checks the entire image in RAM, reports STAGED CHECK, then discards it. It never enters
a target power session and cannot be armed later. Test this first with U8 disconnected.
For an isolated, authorized read-only check, `--status`, `--read I`, `--read Q`,
`--read E`, `--read R --sha <expected-sha>` and `--read G` retain the v1 diagnostics.
`--rom-out` and `--eeprom-out` create new raw files; never confuse a capture with
the verified original. `--read X` resets idle command state. Stop on any mismatch.

## ROM operations (not run during development)

For any approved full-image job, obtain an independently verified current ROM SHA-256
and a reviewed target path and SHA-256. Provide `--source`, `--sha`, `--from-sha`
and a new `--log` file. `--from-sha` is mandatory and checked on both fresh ROM
reads, even for a known prior or stock. Selecting stock requires the exact private
stock file and hash with `--rollback`, never `--write`. No automatic rollback occurs.

| Job | Explicit choice and matching `--arm` argument |
| --- | --- |
| Strict candidate | `--write --arm ARM-SELECTED-ROM` |
| Strict stock | `--rollback --arm ARM-STOCK-ROLLBACK` |
| Preserve-current candidate | `--write --preserve-current-eeprom --arm ARM-SELECTED-ROM-PRESERVE-0040` |
| Preserve-current stock | `--rollback --preserve-current-eeprom --arm ARM-STOCK-ROLLBACK-PRESERVE-0040` |

Preserve-current jobs also require `--current-a <capture-a.bin> --current-b <capture-b.bin>`.
Both files and all live EEPROM passes must match the verified profile except for the
single observed `0040` byte (00 instead of FF). All pairing offsets must match. Strict
mode requires the exact backup. Neither ROM mode erases or programs EEPROM. The
existing ROM sequence, conditional config/info restoration and fresh readback checks
are retained. Standalone maintenance commands are separate from the image protocol;
they are never used to transfer, program or roll back a selected image.

The program invocation uploads again in its own session. Only after matching STAGED
does the host send the operator's typed ARM, with both digests and a one-shot tag.
If the link drops after authorization the job may already be in progress. Never resend;
collect the remaining evidence passively or recheck with fresh reads. A missing pulse
log is not proof of missing programming pulses. The host fails incomplete telemetry
even if the target readback passed.

## Wire format

USB CDC, binary-safe ASCII hex, one LF-terminated line at a time (CR also terminates).
192-byte line cap. Wait for every response. SHA-256 covers 4096 unmodified bytes
(2048 little-endian 14-bit slots). Data frames have exactly 64 bytes as 128 hex digits.
CRC-32/ISO-HDLC is computed over the two-byte big-endian offset and the 64 raw bytes.

```text
READY USBROM/2 v2.1.0 FW <firmware-source-sha> STOCK <stock-sha>
BEGIN 4096 <mode> <target-sha> <prior-sha>    -> ACK 0000
DATA <offset-4hex> <payload> <crc-8hex>       -> ACK <next-offset-4hex>
END                                          -> STAGED <mode> <target-sha> <prior-sha> <tag-8hex>
ARM-<mode> <target-sha> <prior-sha> <tag>     -> ARMED, evidence, DONE or STOP
```

`mode` is CHECK or the token above without `ARM-`. CHECK uses a zero prior digest
when omitted; it has no ARM transition. Offsets run 0000, 0040, ..., 0FC0; final ACK is
1000. The Pico rejects missing, duplicated, extra, out-of-order, wrong-width, bad-CRC
or high-bit data. END checks stock integrity, reviewed layout and the target SHA-256.
ARM rechecks the data before handing the words to the existing job. A wrong mode,
prior, target or tag invalidates the session. Reset, DTR loss, failure or 15 seconds
of inactivity invalidates staging; no partial resume. The timer tag prevents accidental
stale confirmations, not malicious hosts. The physical USB connection must be trusted.

v2.1.0 removes the v2.0.0 fixed indication tail/UI safeguard; it was specific to that build, not a protocol requirement. The Pico still protects stock vectors, ISR and dimmer, requires a GOTO into populated extension ROM for non-stock images and checks stock integrity and exact pins. The host further restricts reviewed foreground sites; functional behavior must be reviewed separately.

## Offline tests and trace comparison

```text
rustc --edition 2021 --test host.rs -o host-tests.exe -A warnings
.\host-tests.exe --include-ignored
python -B test_selected.py -q
rustc --edition 2021 host.rs -o host.exe -A warnings
python -B compare_usb_trace.py --source <candidate.bin> --sha <candidate-sha> --from-sha <prior-sha> --baseline <pinned-trace.csv> --trace <new-trace.csv>
```

For the two fixture tests set `SELECTED_SOURCE`, `SELECTED_SHA`, `CURRENT_A`,
`CURRENT_B`, and optionally the paired `CURRENT_ROM` and `SELECTED_FROM_SHA`.
These are test inputs, not firmware build pins. The trace harness pipes the Python
uploader's mock frames into the real Rust decoder and RAM validator, compares the
entire simulated trace with the earlier pinned writer, then decodes every word
independently. Use the stock file, stock SHA and matching stock baseline for rollback.
No simulation proves physical USB or electrical timing.
