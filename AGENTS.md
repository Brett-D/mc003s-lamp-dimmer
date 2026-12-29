# Agent instructions: MC003S / WL2610G

Start with [the Pico programming agent runbook](pico/AGENTS.md) before investigating or programming U8. It is the operational checklist for this repository; [the Pico guide](pico/README.md) holds protocol details, [the current J1 wiring diagram](pico/images/pico-w-j1-current-power.svg) shows the receiver fixture, and [the historical J2 photo](pico/images/Pico-W-J2-wiring.png) is reference only.

- Work read-only by default. Do not write/erase U8, change wiring, move hardware or publish private data unless the user explicitly requests that action and provides the necessary backup/image/expected hash.
- Mains and USB must never coexist. Isolate the receiver from the lamp mains stage, disconnect mains and safely discharge stored energy before connecting a Pico, computer or analyzer. Do not probe energized mains.
- Keep all ROM/EEPROM backups, config/trim/info, pairing identifiers, device hashes and raw logs private. Use placeholders in public docs and commands; never put private local paths in Git.
- The Pico UF2 is loaded into **Pico SRAM**. BOOTSEL loads the Pico only; it does not erase or program U8. Distinguish this from a target flash operation.
- Use the [canonical unified public Pico firmware](pico/unified/README.md) for reads and writes; do not mix reader/writer UF2s or old diagnostic builds. The unified build runs in Pico SRAM and requires a private backup for target writes. The older generic public writer is not a strict ROM-only replacement.
- The [USBROM/2 v2 source and agent guide](pico/usb/AGENTS.md) is separate: selected images are uploaded over USB, and a CHECK transfer never powers U8. Never use synthetic fixtures for hardware; preserve the pinned v1 artifacts and require explicit authorization for target writes.
- A `STOP` is not an instruction to retry. Diagnose the failure; the legacy diagnostic reader may need a Pico reload/reset, not a U8 recovery. See the [runbook troubleshooting section](pico/AGENTS.md#legacy-diagnostic-reader-and-id-failures).
- Do not alter the separate modified lamp firmware work as part of Pico documentation or programmer tasks.
