# MC003S: firmware, radio and programmer learnings

This is a public-safe record for the lamp receiver (U8/J1) and rotary remote (U10/J2). It separates physical observations, offline evidence and unverified assumptions. It is not a replacement firmware release, a safety qualification, or authorization to write hardware. The [root README](README.md), [Pico guide](pico/README.md), [agent runbook](pico/AGENTS.md), [current J1 wiring](pico/images/pico-w-j1-current-power.svg) and [historical J2 photo](pico/images/Pico-W-J2-wiring.png) are companion documents.

## Physical A/B and current status

| State | Observed evidence | What it does not establish |
| --- | --- | --- |
| Stock receiver / stock rotary remote | Remote operation worked on the physical board. Stock receiver restoration brought the remote back after a failed modified revision. | Not a measurement of RF range, antenna pattern or a safety qualification. |
| Review 8 | Local lamp touch worked; the handheld did not respond even with a fresh battery. | A failed physical A/B does not identify the exact RF mechanism on its own. |
| Stock restoration after Review 8 | Restoring the factory receiver ROM restored remote operation; preflight config, info and pairing records were preserved. | Matching preservation argues against lost pairing; it is not independent proof of every possible radio variable. |
| Review 10 | Programmed; full program readback verified. Brett subsequently confirmed physical remote preset clicks and dial dimming worked. Radio/gesture fixes also passed offline tests described below. | A physical remote result is not full functional or electrical safety qualification; no claim is made for untested gestures or conditions. |
| Review 11 | Published at [8d85e3d](https://github.com/Brett-D/mc003s-lamp-dimmer/tree/8d85e3db609273f7d7d48eeb4f422c468a977b57/tools). The immediate remote single-toggle behavior and pairing-release ambiguity are documented for follow-up. Program readback verified; Brett reported improved lamp behavior. | Improved behavior is not separate hardware confirmation of the immediate remote toggle or release from pairing. |

The board owner reported the physical results; the analysis below is not an on-air trace. The remote U10 stays stock. The receiver U8 handles local capacitive touch, radio reception and dimming; U8 and U10 backups are not interchangeable.

## Firmware architecture and behavior

The receiver candidate is 14-bit assembly; Rust is the offline assembler, layout-checked stock-derived linker, CPU/peripheral simulator and test runner. C is a separate host gesture reference; no vendor target compiler is implied. The private receiver input is required to link; it and the resulting images are not distributed in this public record.

Stock interrupt vector/ISR, dimmer, RF setup and packet decoder, identity checks, duplicate suppression and EEPROM routines remain in place. Review 10 redirects the touch poll (`0232`), initialization (`03D2`), scheduler (`03DD`), local handler (`03E2`) and pairing-feedback guard (`04EC`) to the unused ROM tail beginning at `064E`. The hook samples `TMR0` at polling and scheduler points to avoid losing reloads, runs a nominal 10 ms gesture service, observes accepted stock remote updates, and applies local requests through the stock dimmer.

Nominal RX CPU frequency is 8 MHz and TX is 4 MHz; these are not measured clocks. The 12 MHz crystal is the RF reference. The following are implemented or simulated behaviors, not physical guarantees:

| Input | Review 10 behavior | Limits |
| --- | --- | --- |
| Single tap | Toggle/recall; initial level 40 | Missing sync can defer an off-state tap until sync returns; this also happens in stock. |
| Double tap | Starts 40/60/90 presets without an interim off; 3 s timeout | Physical repeatability not established. |
| Hold | About 500 ms to enter; about 40 ms per step; reverse on release | Nominal model timing; real touch sensitivity and line conditions remain unmeasured. |
| Hold range | Active 20–90; explicit off is 0 | Not an electrical safety rating. |
| Local vs remote preset | Local touch does not advance the stock remote preset index | After local ON at 40, the first remote short press may reselect 40 instead of advancing to 60 as stock would. |

Local touch does not modify pairing data. Review 10 restored three modeled pairing indication groups from dark; established sync/sensor faults stay dark during pairing. Previously lit pairing can resume after sync returns. Simulated output highs during sync loss are not a guarantee of physical output.

Review 11 changes the short remote click from stock's 40/60/90/off cycle to an immediate toggle: distinct short presses toggle twice without a remote double-click delay, and recall the last nonzero level (initial 40). After local ON at 40, stock selects 60, Review 10 repeated 40, and Review 11 switches off. Dial-up after explicit off starts at 20 then 21; local touch hold starts at 20 after about 500 ms. These are revision-specific offline behaviors; physical Review 10 preset/dial operation was confirmed separately.

## Why earlier tests missed the radio failure

The stock `PA2` sender starts `TP0` and can return in bank 2 at `05AF`. Stock touch entry `033F` clears `STATUS.RP1` before the scheduler resumes at `03E3`. Review 8 instead preserved the incoming bank, so timer/channel state used `131/138/13D` rather than `31/38/3D`. The earlier simulator never advanced `TP0` (so the sender stayed busy), aliased undocumented upper-bank GPRs onto bank 0 and injected decoded packets straight into the FIFO in early tests. Either of the first two assumptions could mask the failure.

Independent replay modeled `TP0` as an 8-bit timer at `Fcpu/8`, with firmware reloads; `INTFLAG` reads are masked by `INTEN`, as described in MCU Core manual §6.10. The bench rejects undocumented upper-GPR accesses instead of guessing their result; an independent replay modeled those reads as zero and writes as ignored. That last behavior is an assumption, **not a silicon measurement**.

| Offline result | Observation |
| --- | --- |
| Channel dwell | In 400 ms of simulated scanning, the intended channel was occupied ~3.7 ms on Review 8 vs ~136–137 ms on stock and Review 10. CE could remain high and polls continue while dwell was wrong. |
| Coarse short-command sweep | Direct U10 ten-copy bursts: 64 phases × dark/lit × 50/60 Hz, with 6000/8192-cycle conversions: stock and Review 10 256/256 each; Review 8 0/256 in the coarse sweep. |
| Finer timing sweep | Found some possible Review 8 receptions; the coarse result is not a reception probability. |
| Counterfactual | A host-only bank correction restored modeled dwell; RP1-only correction restored 256/256 in the timed short-press test. |

Review 10 clears `RP1` before saving context at `0688`, while retaining W and other flags. The physical stock/Review 8/restored-stock A/B and offline replay fit each other; they do not prove a particular silicon behavior or real RF timing.

## Independent review and remaining gaps

- **Touch-debounce overlap:** An accepted remote command during the first one or two touch samples fell through into UI reset at `0769`; retries were correctly filtered as duplicates. A forced-packet test showed a bank-only fix still erased 20/80 accepted commands; Review 10 erased 0/80. It jumps to wait-for-release without clearing the accepted request. Regression: five reads of one short command, one commit, level 40 sustained after release.
- **Feedback masking:** MCU Core manual §6.10 says `INTFLAG` reads are masked by `INTEN`. An off-state gate had disabled the phase interrupt, so feedback could run without visible pulses. Review 10 explicitly enables `INTIE` for normal feedback from dark, preserves the stock loop counter's Z result, skips indication for either latched fault and leaves dark pairing with a zero output timer.
- **Timeout and sensor simulation:** Earlier firmware cleared only the low poll byte; slow but completed conversions accumulated high-byte counts and falsely latched both controls off. A 12-cycle mock hid the failure; 6000/8192-cycle conversions reproduced it after 127 completed scans in the old model. Both bytes now reset per completed scan; true stalls latch off, bypass slow retries and inhibit feedback. Baseline is distinct from fault flags. Contact requires the stock filter and >96 drop counts; a held contact releases within 48 counts in the synthetic model.
- **Sync and output:** Sync recovery requires three valid transitions. A short valid train can still cause output; an off-state tap during sync loss can apply on return. No simulator output high is an electrical guarantee. Real RF, touch latency/distribution, silicon bank behavior, output waveforms and line safety remain unproven.
- **Review 11 pairing-release ambiguity:** The immediate remote toggle should not be treated as independently physically confirmed merely because program readback passed or Brett reported improved lamp behavior. Verify separately whether a short remote click toggles as intended and whether the receiver exits pairing when expected; do not treat pairing release as proven from this evidence.
- **Pairing-release details:** Review 11's guard consumes the next sequence for 155 ticks (about 1.55 s after feedback, about 2.2 s total); a lost release advances the sequence so the next click works. An EE-only hold can suppress an early genuine tap; missing EE or a repeated EE can make release resemble a click. Offline Review 11: 44 tests, 256/256 timed short bursts, and 128/128 independent rapid pairs; duplicates count once. Dark after pairing can have raw level 35 with timer zero. These are not hardware or electrical safety confirmations.
- **Independent emulator:** The lamp peer keeps emulator source work separate from this documentation branch. Do not copy private captures or duplicate the emulator publication here.

Review 10 offline evidence includes 43 Rust unit tests, a host C/assembly comparison and six saved-image suites. The timed U10 bursts gate on CE, channel, RX rearming, 1 ms settling and 0.8 ms packet assumptions. A slow-hold test is about 504 ms, steps about 40 ms and presets about 3.01 s. These are model results, not measured RF, clocks, noise, touch sensitivity or safety.

## Programmer and USBROM protocol

Public source is available in [the generic Pico tool](pico/README.md), [unified reader/writer](pico/unified/README.md), and [USBROM/2 v2.1.0](pico/usb/README.md). The branch preserves wiring and agent guidance. Do not overwrite pinned v1/private writer artifacts. The v2.1.0 safeguards require a GOTO into populated extension ROM for non-stock images; stock vectors, ISR and dimmer are protected. The host additionally restricts reviewed foreground sites. The v2.0.0 fixed indication tail/UI restriction was build-specific, not a protocol requirement.

- BOOTSEL loads Pico SRAM for the generic tool; it does not erase or program U8. The separate USBROM persistent build is a Pico-flash UF2 and still does not program U8 by itself. Keep these distinct.
- `J1-1/2/3` are SDA/SCK/MODEL: U8 pins 9/8/6 via GP2/3/4 physical pins 4/5/6 through 1 kOhm. `J1-4` is U8 pins 12/14 VDD/RFVDD on GP6–GP9, physical pins 9–12 tied; `J1-5` is U8 pin 2 VSS to Pico GND pin 3. GP26 pin 31 senses VDD through 10 kOhm. GP5 is unused; never connect Pico 3V3 OUT alongside GPIO power. Verify header continuity; never connect USB to a lamp attached to mains.
- ROM is 2,048 × 14-bit words (4,096 bytes in little-endian 16-bit slots), EEPROM 128 bytes, config eight words and info 16 words. Preserve config/trim/info and raw EEPROM separately; never copy trim between chips or shift EEPROM by four. `3F1A` is the tested family ID; `3F25` is another known ID, not silicon proof.
- The config/info page erase is `0B+0`, `0E` without `0C`; it clears config/info including trim, not ROM. ROM erase is `0B+0`, eight `(06,00)` pairs, `0B+0`, `0C,0E`; it clears program words and leaves info. EEPROM erase is separate and reads `FF`. A STOP is not permission to retry.
- USBROM CHECK uploads 4,096 bytes, checks CRC/SHA/layout and discards them without powering U8 or leaving an armable session. Full jobs require a separate typed ARM matching mode, target hash, prior hash and a one-shot transaction tag. The host waits for each ACK; no automatic retry/rollback. Keep raw backups and captures outside Git.

## Publication boundary

This writeup is public-safe. It does not include raw ROM/EEPROM, pairing IDs, device-specific hashes, private UF2s, captures/logs or local paths. The [sanitized firmware source and synthetic tests](https://github.com/Brett-D/mc003s-lamp-dimmer/tree/8d85e3db609273f7d7d48eeb4f422c468a977b57/tools) are published separately; the [earlier published source](https://github.com/Brett-D/mc003s-lamp-dimmer/tree/229435afc3a4e22b3921f43ffe8154867e75bc16/tools) contains `tools/{full,gestures}.asm`, `tools/src/{full,asm,bench,main}.rs`, `tools/model/` and build helpers. The lamp peer owns [the public emulator source](https://github.com/Brett-D/mc003s-lamp-dimmer/tree/80b6f62da437f9fb64608c6d4dd403f2757f10a9/emulator) separately. Neither is copied here under this documentation commit. The public USB source is updated without overwriting pinned artifacts.
