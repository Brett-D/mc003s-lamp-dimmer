MC003S | Receiver firmware changes and offline bench
===================================================

SOURCE FOR SIMULATION ONLY. Not a flash-ready firmware image or programmer.
Do not flash gestures.w14, append it to a receiver capture, or flash the
linked-NON-FLASHABLE.bin candidate. No input image is rewritten. The paired
test uses a synthetic logical fixture, not raw EEPROM files. Raw EEPROM
address alignment is unproven. Do not shift, rewrite or treat captures as
validated restore images. A raw byte-for-byte fixture does not establish
whether the real receiver is paired.

Start here
----------
The current receiver integration is the "full" build (Review 11), not
the earlier "link" experiment. See "Full receiver candidate source" and
"Radio regressions and limits" below for its behavior and checks. The
fragment, earlier link and output-disabled diagnostic are separate
experiments with different timing and limits.

  full.asm, gestures.asm    Native 14-bit hook and local gesture routines
  remote.asm                Accepted handheld clicks and pairing release
  src/asm.rs, src/full.rs   Offline assembler and stock-layout linker
  src/bench.rs              Receiver, timing, fault and radio scenarios
  src/cpu.rs                Instrumented CPU with RAM and context guards
  src/peripherals.rs        Virtual board, timers, touch sensor and FIFO
  model/                    Independent host C gesture model and traces
  hook.asm, diagnostic.asm  Earlier link and output-disabled experiments

The Rust program runs on the host, not the lamp. The instrumented CPU
supports partial programs, virtual placement of the gesture fragment,
address ownership checks and interrupt injection. No hardware, raw ROM,
pairing data or external crates are needed to run the Rust unit tests:

    cargo test --offline --locked
    cargo run --offline --locked -- ui-time-check

Run these commands in the tools directory. Linking a complete receiver
image requires your own compatible receiver ROM. Keep it, all generated
images and any local capture pins outside version control.

Review 8 worked for local touch on the test lamp but not for the handheld.
Restoring stock restored remote operation without a pairing change. The
Review 10 program readback matched the intended image. On the test lamp
the handheld button again cycled presets and the dial dimmed the lamp.

Review 11 was flashed and its program readback verified. The tester
reported that the light was much better, but did not separately confirm
the remote toggle on hardware. The click and pairing-release results
below are simulations. Neither readback nor a functional observation on
one board establishes electrical safety.

Earlier touch-only experiments (v6)
-----------------------------------
* The factory filter can time out a contact. In four simulated
  4.5-second holds from off, the filter reported release at tick 324 or
  162. The UI stopped at 78 or 37, not 90. We retained the requested
  40 ms step and did not change calibration, the filter or the output.
  A continuous full-range sweep is not established.
* Checks at 299/300/301 ticks and with one- and two-sample noise passed.
* Interrupt placements across four simulated caller banks covered
  observation, tap, preset and hold paths. Stock dial changes cancelled
  pending taps and took precedence over a pressed or held finger.
* The touch fragment used 11 private bytes. The C and assembly
  traces agreed on 211,324 level results. This compares two UI models,
  not a modified hardware image. The linked target checks radio commands
  after local changes and confirms that local requests leave the stock
  preset index unchanged.

Touch fragment scope (not the full build)
-----------------------------------------
The UI no longer decodes packets, filters sequence numbers, tracks the dial
position, implements the handheld button, changes pairing or selects a
radio channel. In particular the v5 first-sequence-zero workaround is NOT
part of v6. Only the unmodified stock image interprets radio frames in the
bench. The UI accepts filtered local contact samples and notifications of
the brightness the receiver has already selected. It proposes logical
levels. It never writes a timer, a port, pairing memory or the power stage.

  Local single tap   Toggle off / recall last nonzero level (initially 40).
  Double tap         Enter preset mode at 40, no interim off request.
  Further taps       60, 90, 40; each tap restarts the 3 s timeout.
  Idle timeout       Keep the selected level. Subsequent taps toggle.
  Hold               Start at 500 ms. Step every 40 ms and stop at limits.
  Release hold       Remember level in RAM; reverse on the next hold.
  External update    Cancel pending touch; ignore any held finger until up.

Timing assumes a logical sample every 10 ms. Both edges have three-sample
debounce. The single tap waits 300 ms from debounced release to allow the
second contact to start. A hold cancels preset mode. The hold floor is 10;
holding from off starts at 10 and holding below the floor moves up. An
observed external level may be 0..90. Observing zero preserves tap memory.
The controller powers up off and ignores a finger held through reset.

Model contract
--------------
model/lamp.c and gestures.asm implement the same behavior separately.
lamp_tick consumes a logical touch sample. lamp_observe receives a level
once per accepted external action, not every packet, retry or idle tick.
An invalid level is rejected. The fault input is a host test fixture: it
latches this UI off until reset. It is not a remote command and cannot
make a non-running CPU or a separate factory output fail safe.

The assembler fragment uses 11 bank-0 bytes, hex 61..6B: event, requested
level, memory, observed level, phase, sample count, release count, flags,
pending-tap counter and two preset timer bytes. Events are 0 release,
1 contact, 2 observe, F0 simulated fault, FF reset. No raw radio bytes
belong on this interface. The guard checks direct operands and watches
resolved indirect accesses, including the receiver channel-table index.
Exercising every indirect site does not prove every possible pointer value.

Build and run on Windows
------------------------
Extract to a writable folder. Use a Visual Studio Developer Command Prompt
with the MSVC C compiler and Rust 1.88+ on PATH. No external crates required.

    verify.cmd

Optionally set RX_CAPTURE and TX_CAPTURE to your own compatible receiver
and handheld input paths (not distributed).
The wrapper requires a SHA-256 pin for every supplied capture. Set
RX_SHA256 and/or TX_SHA256 in your environment, or create the untracked
tools\local\rom-hashes.cmd (for example, set "RX_SHA256=..."). No capture
hashes are distributed in this repository. Without capture arguments,
the wrapper runs only host checks and does not require hashes.

    verify.cmd "%RX_CAPTURE%" "%TX_CAPTURE%"

The wrapper checks input hashes, runs Rust tests, compiles host C checks,
assembles a new offline fragment and compares the C and assembly traces.
With captures, it also runs the corresponding stock simulations and a
linked target simulation. A receiver capture additionally builds
target\linked-NON-FLASHABLE.bin. Read any errors; a successful run is not
a hardware qualification.

The release executable is under target\release. Examples:

    mc003s-tools inspect receiver.bin
    mc003s-tools asm gestures.asm demo.w14
    mc003s-tools check demo.w14 < events.txt
    mc003s-tools stock-check receiver.bin demo.w14
    mc003s-tools pair-check remote.bin receiver.bin demo.w14
    mc003s-tools compare-presets receiver.bin demo.w14
    mc003s-tools linked-check receiver.bin
    mc003s-tools timing-check receiver.bin
    mc003s-tools ui-time-check
    mc003s-tools link receiver.bin linked-NON-FLASHABLE.bin

The link command creates a fresh output file and never overwrites an input.
The linked candidate requires a reviewed stock receiver and is explicitly
NON-FLASHABLE. The output is a full 2,048-word 14-bit image (4,096 bytes);
it contains device data and must stay local/ignored. The custom assembler
and linker are not a vendor-qualified target toolchain.

Direct commands use layout checks, not the wrapper's hash checks. The
trace format is ACTION EXPECTED_LEVEL, starting with reset 0. Actions:
reset, fault, up, down, level:N where N is a decimal byte. The assembler
emits unpadded little-endian 14-bit words. The offline fragment has no
vectors or target wrapper; the linked command adds target hooks separately.

Linked target integration (still unqualified)
--------------------------------------------
The stock foreground touch call is redirected to a bank-zero hook. Stock
radio/EEPROM routines are not patched. The hook observes a stock sequence
change once and uses the stock dimmer formula for local levels. The hook
saves W/STATUS and returns without changing the caller stack. The stock
interrupt is patched at three sites to gate off-state PA3, count missing
edges and latch too-close extra edges. The supervisor is target code; it
is not the v6 host-only fixture. It blanks the timer and PA3 and latches
until reset. The target image's reset hook initializes UI state.

This is not flash-ready: the physical oscillator cadence, PCB phase path,
PA3 behavior, long touch, watchdog thresholds, EEPROM restore alignment and
recovery have not been validated on hardware. The stock filter still
releases a sustained contact early in simulation. The stock preset index
is preserved, not rewritten to follow local changes. The linked target
checks the real stock dimmer formula, radio sequence observation, presets,
tap/recall, context, stack and simulated missing/extra-edge faults.

Matched stock/linked regressions
--------------------------------
At stock touch-filter helper 014B, both images have four foreground return
addresses and reach 5/5 when an ISR enters. The return traces match.
The foreground hook entries are GOTOs, not CALLs; the ISR hooks are also
GOTOs. Removing nested hook calls is not needed to address this 5/5 site.
The ISR itself has no nested call in these paths; the stock path still
uses all five levels and leaves no margin.

The first edge is now treated as arming the extra-edge detector, not as
an extra edge. Stock and linked pass all 32 startup edge phases at 66,667
and 80,000 model cycles. At level 40, both produce 20/20 PA3 rises at
66,667 and 0/20 at 40,000; that is stock timer-period behavior, not a
linked-only output failure. The physical oscillator cadence is unknown.

The separate timing-check command is CHARACTERIZATION ONLY, not UI
acceptance. The 8M fixture reproduces about 203 ms hold onset, 16 ms
steps, and a 1.18 s preset timeout instead of 500 ms, 40 ms and 3 s.
An 80 ms contact followed by a 150 ms or 200 ms gap requests off between
contacts and does not enter preset mode; a 250 ms contact raises 40 to 45
instead of toggling. Remote 90 -> local off -> next stock remote preset
remains off: the stock preset index is intentionally preserved. These
are offline regressions, not physical calibration or a working UI.

Elapsed-time UI model (host only)
--------------------------------
ui-time-check runs a separate Rust model that accepts explicit elapsed
milliseconds, not scan counts. It preserves 30 ms debounce, 500 ms hold,
40 ms ramp steps, 300 ms double-tap window and 3,000 ms presets. It checks
4 ms, 8 ms and irregular 17 ms sampling, including sparse calls that skip
over deadlines. A 200 ms gap does not blank the light, a 250 ms contact
toggles, 450 ms still toggles and 550 ms enters hold. This model has no
target clock integration and does not change the saved linked image. The
target still calls the scan-count UI once per stock scan; a calibrated
monotonic target time source and scheduler are still required.
The stock filter can emit release during a sustained contact, and the
sensor-stall audit still reports output transitions without a UI fault.
Those are separate remaining blockers; no mains output routine was
changed for this host-model work.

Output-disabled receiver diagnostic (simulation only)
----------------------------------------------------
Build separate 4M and 8M fixtures; the existing linked candidate is not
overwritten:

    mc003s-tools diagnostic receiver.bin 4000000 diagnostic-4M-NON-FLASHABLE.bin
    mc003s-tools diagnostic receiver.bin 8000000 diagnostic-8M-NON-FLASHABLE.bin
    mc003s-tools diagnostic-check receiver.bin 4000000
    mc003s-tools diagnostic-check receiver.bin 8000000
    mc003s-tools diagnostic-image-check receiver.bin 4000000 diagnostic-4M-NON-FLASHABLE.bin
    mc003s-tools diagnostic-image-check receiver.bin 8000000 diagnostic-8M-NON-FLASHABLE.bin
    mc003s-tools diagnostic-static-check receiver.bin diagnostic-4M-NON-FLASHABLE.bin

The diagnostic patches only stock startup and the touch busy-loop entry.
Factory ISR vectors and ISR words remain byte-identical and are not
reachable from diagnostic boot. It disables interrupts and TC0, makes PA3
an input with its latch low, deselects radio SPI, and never calls radio or
EEPROM helpers. The UI request is not applied to the stock output level
or timer. Emulator guards reject PA3 activation, interrupt/TC0 enable,
radio select and EEPROM control; every diagnostic step checks these and
the synthetic EEPROM contents.

PA4's latch is set high as the final PORT read-modify-write before its
TRIS direction is changed to output. The reset guard checks both latch
and direction after every instruction; an intermediate PORT write while
PA4 is still an input would otherwise discard the preload.

The target uses TMR0 with a 1:256 prescaler and calls the target UI at
approximately 10 ms intervals independent of scan count. The 4M/8M
constants are synthetic fixtures, not measured clock settings. The
diagnostic UI uses 51 samples for the 500 ms hold threshold to account
for the first sample at time zero; the saved linked candidate retains its
original 50-sample encoding. A stable idle touch baseline prevents stock
recalibration from inventing release during continuous contact. The
diagnostic latches a UI fault after a bounded touch stall. No physical
pinout, rail, oscillator, isolation or recovery is qualified here.

The static checker tracks STATUS bank bits, rejects PA3 activation in
port banks and PA3 output-direction enable in TRIS banks, explores both
bit-test and DEC/INCR skip-on-zero paths, and rejects direct PCL/PCLATH
escapes and branches outside the touch/reset/hook/UI regions. It is
conservative after calls and does not prove arbitrary indirect FSR paths
or physical safety. The diagnostic release comparison is 16-bit and keeps
the 10-count tolerance across byte boundaries; the matrix also records
the internal raw sample, not only the synthetic input.

Full receiver candidate source (nominal 8 MHz)
---------------------------------------------
The full build hooks foreground touch, scheduling, bounded polling,
accepted commands and pairing feedback. Factory ISR, dimmer, RF setup,
identity checks, duplicate rejection, dial and EEPROM routines remain
byte-identical. No handheld update is needed.

Remote click behavior (Review 11)
---------------------------------
Each distinct accepted DD/49 immediately toggles off or recalls the last
nonzero brightness (initially 40). There is no remote double-click window;
the dial adjusts brightness. After explicit off, turning the dial up starts
at the active minimum of 20 instead of recalling the previous brightness.
Local touch gestures keep their own timing.
After stock commits the sequence at 018B, the branch at 018C checks the
command in the eight-byte FIFO. Other commands retain the stock dispatch.
The new handler occupies 0340..0371 within the stock touch routine already
bypassed by the 03E2 hook. It uses the existing request and memory, not
the factory preset index or a new EEPROM record.

An accepted EE hold still runs stock pairing and feedback. The 0503 hook
restores power/brightness and guards the next sequence (including FF to
00) for 155 ten-millisecond ticks after feedback. The handheld can send a
DD/49 on release. The guard consumes that sequence once, not the next
arbitrary click. A missed release burst advances the transmitter sequence
and the next click is accepted; a dial command clears the guard. If the
handheld sends EE alone, a genuine next-sequence click inside the guard
is indistinguishable from release and can be ignored. If no EE reaches
the receiver, it cannot classify the release as part of a hold. Missing a
second EE during a longer hold can also make release look like a new click.

Clock and integration
---------------------
The receiver config decodes to nominal 8,000,000 CPU cycles/s: 8 MHz IRC,
forced x2, then /2. The 12 MHz crystal is the RF reference, not the CPU
clock. The full builder accepts only 8,000,000; it does not offer a 4M
variant. This is a config decode, not a physical frequency measurement.

The foreground samples stock TMR0 in the scheduler and during each stock
touch-poll iteration. Each sample is used for both delta and baseline;
a 132-count reload is compensated without reading TMR0 again. Polling
prevents multiple reloads from being lost during slow conversions. The
1:64 prescaler and 1,250-tick threshold produce 10 ms UI service. The
500 ms hold, 40 ms ramp steps and 3 s preset timer are target-code
behavior, not host-only timing fixtures.

    mc003s-tools full receiver.bin 8000000 tap-full-8M-REVIEW-NON-FLASHABLE.bin
    mc003s-tools full-image-check receiver.bin 8000000 tap-full-8M-REVIEW-NON-FLASHABLE.bin
    mc003s-tools full-fault-image-check receiver.bin 8000000 tap-full-8M-REVIEW-NON-FLASHABLE.bin
    mc003s-tools full-touch-image-check receiver.bin tap-full-8M-REVIEW-NON-FLASHABLE.bin
    mc003s-tools full-review-image-check receiver.bin tap-full-8M-REVIEW-NON-FLASHABLE.bin
    mc003s-tools radio-image-check receiver.bin tap-full-8M-REVIEW-NON-FLASHABLE.bin
    mc003s-tools radio-burst-image-check remote.bin receiver.bin tap-full-8M-REVIEW-NON-FLASHABLE.bin

The saved full image is review-only and not approved for flashing. The
exact-image checks cover 250 ms toggle, 200 ms double tap without off,
hold and step timing, preset expiry, release reversal, remote cancellation
during pending/ramp, immediate toggling, touch stall and
stack 5/5. The full candidate clamps remote, local and recalled brightness
to 20; zero remains explicit off. The stock output-enable helper is not
patched. The foreground tracks serviced sync transitions through OPTION
bit 6, faults after several missing periods, and restores the remembered
level only after three consecutively valid serviced transitions return.
The first edge starts a fresh timing window; subsequent gaps must be at
least about 7.2 ms and less than about 12.3 ms. The 1/5/7/13/15/17/20 ms
and alternating 7/15 ms fixtures stay off; nominal and 95–105% 50/60 Hz
cadence fixtures recover.
A local contact during the edge fault cancels pending restore but preserves
remembered brightness.
A real sensor fault separately suppresses the stock indication path and
overrides edge recovery and later remote commands.
The indication gate executes the original MOVR 74 first, preserving Z
for the stock loop. It enables INTIE for normal feedback even from dark;
a latched sensor or sync fault bypasses feedback. Paired dark/lit and
unpaired fixtures visit 04FC six times. After pairing from dark, the
factory level of 35 with a zero timer is not an on request.
The poll timeout counters use bank-zero 2A/2B,
separate from live bank-zero ID 20/21; stock reset clears both, and every
completed touch conversion clears both again unless the sensor fault is
already latched. The stock poll loop retains CLRWDT and restores the bank
before the stock busy-bit test. The true-stall threshold is 0x1000 poll
iterations (about 17 ms in the model). The timeout disables the external
interrupt and stops TC0 and PA3; subsequent polls return immediately.
The 16-bit baseline resides in 41:7F, separate from the supervisor flags.
Press requires the stock contact bit and a drop of at least 97 counts.
Release within 48 counts of the baseline tolerates residual drift. These
are synthetic thresholds, not measured touch sensitivity. The sequence
byte is 4F, after the stock eight-byte FIFO at 47..4E. Stock touch code
uses 33 and 36 indirectly. The emulator guards resolved stock accesses.
The full-touch-image-check runs 12 through 32,000 CPU cycles per conversion
at 50/60 Hz, plus linked raw-value latency and true stalled-conversion
controls. The 20,000/32,000-cycle cases use a longer contact than the
100 ms cases. The 6,000/8,192-cycle cases also assert wall-clock hold,
step and preset timing, plus 50/60 Hz recovery across 12 phases.
The fixture is not a physical conversion-time measurement.
The full-review-image-check compares lasting drift and gradual approach,
raw 16-bit samples, held pairing from dark and lit, and sensor/sync overlap
from a confirmed remote-lit state.
A tap while already off and sync absent can produce stock-compatible pulses
when sync returns. That limitation is tested, not claimed safe.

Radio regressions and limits
----------------------------
The stock PA2 sender returns in bank 2 when it starts TP0. At 03E2 the
touch hook must clear RP1 before saving STATUS, just as stock 033F does.
Otherwise 03E3 and the channel scheduler can access 131/138/13D instead
of 31/38/3D. Earlier tests left TP0 stopped and mirrored these addresses
into bank 0. Both assumptions hid the error. The WL2610G core manual
v1.4 table 5-2 does not specify GPRs at 120..13F or 1A0..1BF. The bench
now rejects such accesses; it does not assert how silicon handles them.
The model uses the stock 8-bit TP0 mode (Fcpu/8, preload 99h, software
reload and interrupt handling, section 6.5) and reads INTFLAG masked by
INTEN (section 6.10). Timer phase and pin loading are not measured.

radio-image-check compares both sender paths, bank at 03E3, time tuned
to channel 38, pairing indication, wrong identity and duplicate handling.
It injects a toggle during each of the first two touch debounce samples.
An accepted command must cancel pending touch without resetting the UI;
four repeats must not commit again. These FIFO fixtures isolate dispatch,
not reception.

radio-burst-image-check executes the direct handheld ROM at nominal 4 MHz
and replays its ten short-press copies at the recorded model intervals.
The fixture derives a matching logical ID in memory, not from a raw dump.
For each receiver it sweeps 64 start phases, dark and locally lit, at
60/50 Hz with 6000/8192-cycle touch conversions. Delivery requires CE
high, RX enabled on the transmitted channel, an empty FIFO and continuous
tuning (1 ms settling + 0.8 ms packet, assumed). Reception clears Start_RX
until software re-arms it (WL2610G radio manual sections 7.3 and 8).
The tests require a single commit and the expected output. After local ON
at 40, stock selects 60; Review 10 repeated 40; Review 11 switches off.
This does not model RF demodulation, real oscillator/settling tolerances,
power, interference, physical touch latency or the output waveform.

The channel-gated sweep accepted 256/256 short presses on both stock and
Review 10. An independent comparison assuming unmapped reads return zero
and writes are ignored gave 0/256 on Review 8. Clearing RP1 alone restored
256/256 in that comparison. This is evidence for a cause, not a silicon
specification. A separate issue affected accepted commands during touch
debounce: one or two samples could fall through into reset before retries
were discarded as duplicates. The observation path now waits for release.

Safety and private data
-----------------------
This bench contains no programmer. The lamp contains mains circuitry.
Do not connect a USB programmer or grounded test equipment to an energized
lamp. Do not assume the receiver is isolated. Keep stock backups, EEPROM,
generated binaries and local pins private. Never use a simulated fixture
as an EEPROM restore image.

What the earlier fragment comparisons mean
------------------------------------------
The stock bench executes the captured program from reset with synthetic
EEPROM and peripherals. It checks stock commands and timer values against
the reference behavior, then checks that the UI can recall reported levels.
The paired bench passes each virtual handheld payload to the stock receiver.
For the three known command bursts, the bench observes the stock sequence
change as a notification and checks that repeats do not notify the UI.
It assumes a pre-paired fixture. It does not test physical RF or pairing.

The touch fixture observes the factory filter and computes a separate UI
request. The original touch handler still runs in the reference image.
The PC-only logical lamp uses the new request, but the original GPIO in
the simulated receiver still follows the stock code. A stock command after
a touch is evaluated against the factory state, not the new UI request.
This is a one-way comparison, not a linked firmware or proof of end-to-end
behavior on a modified device.

The two inputs share an emulated PC address range, RAM, clock and stack in
the timed tests. Branch relocation is virtual at instruction fetch. The host
models the call boundary and W/STATUS restoration. No executable hook is
installed. The controller does not own the factory interrupt handler.

Remaining limits
----------------
The full-length hold diagnostic reports whether continuous contact is lost
before the requested level can reach the upper stop. The stock model can
show a PA3 rise while off after timing edges stop,
a blocked foreground loop on sensor stall, and a filtered release under
long constant contact. These are simulated observations, not measurements.
The two timebase fixtures and 50/60 Hz scenarios use synthetic timing. The
v6 offline bench's PC supervisor owns fault detection and logical output
suppression; the linked candidate has separate target ISR logic. Neither
physical timing nor real fail-safe behavior is established. No physical
lamp, programmer or live electrical test is part of this build.
