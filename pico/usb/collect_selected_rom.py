import argparse
from collections import defaultdict
from contextlib import nullcontext
import hashlib
from pathlib import Path
import re
import struct
import sys
import time
import zlib

from image_validation import CONFIG, EEPROM_HASH, INFO, KNOWN_PRIOR_HASH, STOCK_HASH, eeprom, hash_pin, validate

TOKEN = "ARM-SELECTED-ROM"
ROLLBACK = "ARM-STOCK-ROLLBACK"
PRESERVE = "ARM-SELECTED-ROM-PRESERVE-0040"
PRESERVE_STOCK = "ARM-STOCK-ROLLBACK-PRESERVE-0040"
PRESERVED = "DONE - ROM verified; current EEPROM 0040 preserved"
DONE = "DONE - selected ROM verified; config/info/EEPROM unchanged"
PULSE_ROW = re.compile(r"PULSE ([0-9a-fA-F]{4}) ([0-9a-fA-F]{4}) ([0-9a-fA-F]{4})")


def serial_lines(serial, deadline):
    pending = bytearray()
    while time.monotonic() < deadline:
        chunk = serial.read(min(serial.in_waiting or 1, 8192))
        if not chunk:
            continue
        pending.extend(chunk)
        rows = pending.split(b"\n")
        pending = rows.pop()
        for row in rows:
            line = row.decode("ascii", errors="backslashreplace").strip()
            if line:
                yield line
        if len(pending) > 8192:
            raise ValueError("serial stream has no line boundary; do not re-arm")
    if pending:
        raise ValueError("timeout with an incomplete serial frame; do not re-arm")

def ready_hash(line):
    match = re.fullmatch(r"READY USBROM/2 v2\.0\.0 FW ([0-9a-f]{64}) STOCK ([0-9a-f]{64})", line)
    if not match or match[2] != STOCK_HASH:
        raise ValueError("incompatible USB programmer or stock pin; no command sent")
    return match[1]


def send_frame(serial, text):
    frame = text.encode("ascii") + b"\n"
    if serial.write(frame) != len(frame):
        raise ValueError("short USB write; stopped without retry")
    serial.flush()


def upload_image(serial, lines, selected, sha, prior=None, arm=None):
    # Send only the exact bytes validated in memory, never reopen a changing path.
    raw = struct.pack("<2048H", *selected)
    target = hash_pin(sha)
    if hashlib.sha256(raw).hexdigest() != target:
        raise ValueError("upload bytes differ from target SHA-256")
    if arm is not None:
        if arm not in (TOKEN, PRESERVE, ROLLBACK, PRESERVE_STOCK) or not prior:
            raise ValueError("explicit ROM ARM and prior pin required")
        if (target == STOCK_HASH) != (arm in (ROLLBACK, PRESERVE_STOCK)):
            raise ValueError("stock requires explicit rollback")
    mode = arm[4:] if arm else "CHECK"
    source = hash_pin(prior) if prior else "0" * 64

    def receive():
        line = next(lines, None)
        if line is None:
            raise ValueError("upload timeout; no retry")
        if line.startswith("STOP"):
            raise ValueError(line)
        return line

    send_frame(serial, f"BEGIN 4096 {mode} {target} {source}")
    ack = receive()
    # Periodic READY may already be queued when BEGIN is sent.
    while ack.startswith("READY"):
        ready_hash(ack)
        ack = receive()
    if ack != "ACK 0000":
        raise ValueError("BEGIN not acknowledged")
    for offset in range(0, 4096, 64):
        chunk = raw[offset:offset+64]
        crc = zlib.crc32(offset.to_bytes(2, "big") + chunk)
        send_frame(serial, f"DATA {offset:04X} {chunk.hex()} {crc:08X}")
        if receive() != f"ACK {offset + 64:04X}":
            raise ValueError(f"missing or incorrect ACK for {offset:04X}; no retry")
    send_frame(serial, "END")
    staged = receive()
    match = re.fullmatch(fr"STAGED {mode} {target} {source} ([0-9a-f]{{8}})", staged)
    if not match:
        raise ValueError("staged operation, target, prior or session mismatch; no ARM sent")
    if arm is not None:
        send_frame(serial, f"{arm} {target} {source} {match[1]}")


class Collector:
    def __init__(self, selected, sha, from_sha=None, current_sha=None):
        self.selected = selected
        self.sha = sha.lower()
        self.current_sha = current_sha
        self.completion = PRESERVED if current_sha else DONE
        self.from_sha = hash_pin(from_sha) if from_sha else None
        self.events = defaultdict(list)
        self.pulses = set()
        self.bad_pulses = 0
        self.step = None
        self.done = False

    def feed(self, line):
        if line.startswith("FLASH PREF "):
            parts = line.split()
            kind = parts[2]
            phase = int(parts[3], 16)
            values = tuple(int(x, 16) for x in parts[4:])
            self.events[(kind, phase)].append(values)
        elif line.startswith("FLASH STEP "):
            self.step = int(line.split()[2], 16)
        elif line.startswith("PULSE"):
            # These rows are buffered on the Pico after the job. Drain through DONE/STOP
            # even when a damaged row cannot be counted as evidence.
            match = PULSE_ROW.fullmatch(line)
            if not match:
                self.bad_pulses += 1
                return
            index, before, after = (int(v, 16) for v in match.groups())
            if index in self.pulses or not (3000 <= before <= 3600 and 3000 <= after <= 3600):
                self.bad_pulses += 1
            else:
                self.pulses.add(index)
        elif line.startswith("STOP"):
            raise ValueError(line)
        elif line.startswith("DONE"):
            if line != self.completion:
                raise ValueError(f"unexpected completion: {line}")
            self.done = True

    def require(self, kind, phase, expected):
        actual = self.events.get((kind, phase), [])
        if len(actual) != 1 or actual[0] != expected:
            raise ValueError(f"{kind} {phase:04X} missing, repeated or mismatched")

    def row(self, phase):
        values = self.events.get(("INFO", phase), [])
        tail = self.events.get(("INFO", phase + 8), [])
        if len(values) != 1 or len(tail) != 1:
            raise ValueError(f"INFO {phase:04X} missing or repeated")
        return values[0] + tail[0]

    def rom_hash(self, phase, base=0x100):
        digest = b""
        for i in range(8):
            values = self.events.get(("HASH", base + phase * 0x10 + i), [])
            if len(values) != 1 or len(values[0]) != 2:
                raise ValueError(f"readback hash {phase:04X} missing or repeated")
            digest += b"".join(v.to_bytes(2, "big") for v in values[0])
        return digest.hex()

    def finish(self):
        if not self.done or self.step != 5:
            raise ValueError("missing successful completion or wrong final step")
        for phase in (0x10, 0x11):
            self.require("ID", phase, (0x3F1A, 0x3F1A))
            self.require("CFG", phase, CONFIG)
            if self.row(phase) != INFO:
                raise ValueError(f"INFO/trim preflight mismatch at {phase:04X}")
            self.require("EEPROM", phase, (0, 0xFFFF, 0))
        kinds = []
        for phase in (0x10, 0x11):
            values = self.events.get(("ROM", phase), [])
            if len(values) != 1 or len(values[0]) != 2 or values[0][0] not in (1, 2, 3, 5):
                raise ValueError("preflight ROM missing or unsafe")
            kinds.append(values[0][0])
        if kinds[0] != kinds[1]:
            raise ValueError("preflight ROM classifications changed")
        if kinds[0] == 2 and self.rom_hash(0x10) != self.sha:
            raise ValueError("preflight selected ROM hash mismatch")
        if kinds[0] == 3 and self.rom_hash(0x10) != STOCK_HASH:
            raise ValueError("preflight stock ROM hash mismatch")
        if kinds[0] == 5 and self.rom_hash(0x10) not in (KNOWN_PRIOR_HASH, self.from_sha):
            raise ValueError("preflight known-prior ROM hash mismatch")
        if kinds[0] == 1 and self.rom_hash(0x10) != hashlib.sha256(bytes(4096)).hexdigest():
            raise ValueError("preflight blank ROM hash mismatch")
        if self.rom_hash(0x10) != self.rom_hash(0x11):
            raise ValueError("preflight ROM hashes differ")
        if self.from_sha and self.rom_hash(0x10) != self.from_sha:
            raise ValueError("installed ROM differs from --from-sha")
        self.require("ID", 0x60, (0x3F1A, 0x3F1A))
        self.require("CFG", 0x60, CONFIG)
        if self.row(0x60) != INFO:
            raise ValueError("final info/trim mismatch")
        self.require("EEPROM", 0x60, (0, 0xFFFF, 0))
        self.require("ROM", 0x60, (2, 0))
        if self.rom_hash(0x60) != self.sha:
            raise ValueError("final selected ROM hash mismatch")
        erased = kinds[0] in (3, 5)
        if erased:
            self.require("ROM", 0x30, (1, sum(v != 0 for v in self.selected)))
            self.require("EEPROM", 0x30, (0, 0xFFFF, 0))
            if self.rom_hash(0x30) != hashlib.sha256(bytes(4096)).hexdigest():
                raise ValueError("post-erase ROM not blank")
        program = self.events.get(("CHECK", 0x50), [])
        if kinds[0] == 2:
            self.require("CHECK", 0x50, (2, 0, 0))
            expected = 0
        else:
            if len(program) != 1 or len(program[0]) != 3 or program[0][0] != 3 or program[0][1] not in (0, 1):
                raise ValueError("ROM program/config-restoration diagnostics missing")
            restore = program[0][1]
            expected = sum(2 for v in self.selected if v) + 2 + 8 * restore
            if erased:
                expected += 1
                post = self.events.get(("CHECK", 0x30), [])
                if post != [(1, restore, 0)]:
                    raise ValueError("post-erase/config-restoration diagnostics mismatch")
            elif restore:
                raise ValueError("preflight config exact; cannot restore during blank resume")
        info_restore = self.events.get(("CHECK", 0x40), [])
        if info_restore:
            if not erased or info_restore != [(2, 0, 0)] or self.row(0x42) != INFO:
                raise ValueError("info restoration diagnostics missing or invalid")
            expected += 32
        if self.current_sha:
            self.require("CHECK", 0x01, (0x40, 0xff, 0))
            phases = [0x10, 0x11, 0x60]
            if erased:
                phases.append(0x30)
            if info_restore:
                phases.append(0x42)
            for phase in phases:
                self.require("EEPROM", phase, (0, 0xffff, 0))
                if self.rom_hash(phase, 0x800) != self.current_sha:
                    raise ValueError(f"current EEPROM hash mismatch at {phase:04X}")
        elif self.events.get(("CHECK", 0x01)):
            raise ValueError("unexpected EEPROM preservation mode")
        indices = set(range(expected))
        if self.bad_pulses or self.pulses != indices:
            raise ValueError(
                f"target readback verified; incomplete pulse telemetry: "
                f"{len(indices & self.pulses)}/{expected} valid, {len(indices - self.pulses)} missing, "
                f"{self.bad_pulses} malformed/invalid/duplicate, {len(self.pulses - indices)} unexpected. "
                "Do not re-arm; use read-only Q and R for fresh readback."
            )


def preserve_inputs(backup_path, current_a, current_b):
    backup = eeprom(backup_path)
    if current_a.samefile(current_b):
        raise ValueError("two separate EEPROM captures required")
    a, b = current_a.read_bytes(), current_b.read_bytes()
    if len(a) != 128 or a != b:
        raise ValueError("incomplete or inconsistent EEPROM captures")
    if backup[0x40] != 0xff or a != backup[:0x40] + b"\x00" + backup[0x41:]:
        raise ValueError("expected only the observed EEPROM 0040 difference; ARM not sent")
    return hashlib.sha256(a).hexdigest()


class Capture:
    def __init__(self):
        self.rom = {}
        self.digest = {}
        self.eeprom = {}
        self.fields = {}
        self.invalid = False

    def feed(self, line):
        parts = line.split()
        if line.startswith("ROM HASH "):
            if len(parts) != 5 or not all(re.fullmatch(r"[0-9a-fA-F]{4}", x) for x in parts[2:]):
                raise ValueError("malformed ROM hash")
            index = int(parts[2], 16)
            if index >= 8 or index in self.digest:
                raise ValueError("duplicate or out-of-range ROM hash index")
            self.digest[index] = bytes.fromhex(parts[3] + parts[4])
        elif line.startswith(("ROM ", "EEPROM ", "Q EEPROM ")):
            is_rom = parts[0] == "ROM"
            target, size, limit = (self.rom, 2048, 0x3fff) if is_rom else (self.eeprom, 128, 0xff)
            data = parts[2:] if parts[0] == "Q" else parts[1:]
            if len(data) < 2:
                raise ValueError("empty read data")
            start = int(data[0], 16)
            for index, text in enumerate(data[1:], start):
                value = int(text, 16)
                if not 0 <= index < size or index in target or not 0 <= value <= limit:
                    # Keep logging the rest of the failed acquisition, but never save it.
                    self.invalid = True
                else:
                    target[index] = value
        else:
            if line.startswith(("Q CFG ", "Q INFO ")):
                line = line[2:]
            for prefix in ("READ KEY ", "ID ", "Q ID ", "Q VALID ", "CFG RAW ", "CFG TRIM ", "INFO 0068 ", "INFO 0070 "):
                if line.startswith(prefix):
                    if prefix in self.fields:
                        raise ValueError("repeated read diagnostics")
                    self.fields[prefix] = tuple(int(w, 16) for w in line[len(prefix):].split())
                    break

    def finish(self, mode, rom_out=None, eeprom_out=None, expected_sha=None):
        if self.invalid:
            raise ValueError("invalid or duplicate ROM/EEPROM data")
        if "READ KEY " in self.fields and self.fields["READ KEY "] != (3901, 0, 0, 0):
            raise ValueError("incomplete key GPIO check or pad mismatch")
        if mode in ("I", "Q"):
            if self.fields.get("Q ID " if mode == "Q" else "ID ") != (0x3F1A, 1):
                raise ValueError("missing or invalid receiver ID")
        if mode == "Q" and self.fields.get("Q VALID ") != (1, 1, 1, 1):
            raise ValueError("quick read validation failed")
        if mode in ("C", "Q", "CONFIG-READ"):
            alternate = list(CONFIG)
            alternate[1] ^= 1
            if any(self.fields.get(k) not in (CONFIG, tuple(alternate)) for k in ("CFG RAW ", "CFG TRIM ")):
                raise ValueError("missing or invalid receiver config")
        if mode in ("L", "Q", "INFO-READ") and (self.fields.get("INFO 0068 ") != INFO[:8] or self.fields.get("INFO 0070 ") != INFO[8:]):
            raise ValueError("missing or invalid info/trim row")
        if mode in ("R", "G") or rom_out:
            if len(self.rom) != 2048 or len(self.digest) != 8:
                raise ValueError("incomplete ROM or ROM hash")
            raw = struct.pack("<2048H", *(self.rom[i] for i in range(2048)))
            if hashlib.sha256(raw).digest() != b"".join(self.digest[i] for i in range(8)):
                raise ValueError("ROM readback hash mismatch")
            if all(v == 0x3fff for v in self.rom.values()):
                raise ValueError("all-high ROM read; no valid receiver response")
            if expected_sha and hashlib.sha256(raw).hexdigest() != hash_pin(expected_sha):
                raise ValueError("ROM differs from the requested SHA-256; no backup saved")
        if mode in ("Q", "E", "EEPROM-READ") or eeprom_out:
            if len(self.eeprom) != 128:
                raise ValueError("incomplete EEPROM")
        if rom_out:
            with rom_out.open("xb") as output:
                output.write(raw)
        if eeprom_out:
            with eeprom_out.open("xb") as output:
                output.write(bytes(self.eeprom[i] for i in range(128)))


def main():
    p = argparse.ArgumentParser(description="Private selected ROM collector; never automatically retries", allow_abbrev=False)
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--validate", action="store_true", help="offline validation only; no serial access")
    mode.add_argument("--listen", action="store_true", help="listen without sending ARM")
    mode.add_argument("--upload", action="store_true", help="transfer and verify in volatile RAM only; never arm")
    mode.add_argument("--write", action="store_true", help="upload and program a selected candidate; requires --arm")
    mode.add_argument("--rollback", action="store_true", help="upload and verify the pinned stock backup; requires --arm")
    mode.add_argument("--read", choices=["S", "Q", "G", "I", "C", "L", "E", "R", "X"], help="read/status/reset without ARM")
    mode.add_argument("--status", action="store_true", help="alias for --read S")
    mode.add_argument("--command", help="explicit operation: ADDR 0123, ROM-READ 0123, ARM-ROM-WORD 0123 001A, etc.")
    p.add_argument("--source", type=Path)
    p.add_argument("--sha", help="target pin; R/G also compare readback with this pin if supplied")
    p.add_argument("--arm", help="exact typed operation token, required separately for a ROM write or rollback")
    p.add_argument("--from-sha", help="exact installed ROM SHA-256, mandatory for programming and rollback")
    p.add_argument("--stock", type=Path)
    p.add_argument("--eeprom", type=Path)
    p.add_argument("--preserve-current-eeprom", action="store_true", help="ROM job only: require the confirmed raw 0040=00 state and verify it is unchanged")
    p.add_argument("--current-a", type=Path, help="first independent raw EEPROM capture")
    p.add_argument("--current-b", type=Path, help="second independent raw EEPROM capture")
    p.add_argument("--log", type=Path)
    p.add_argument("--rom-out", type=Path)
    p.add_argument("--eeprom-out", type=Path)
    p.add_argument("--seconds", type=int, default=240)
    args = p.parse_args()
    cmd = args.command or args.read or ("S" if args.status else None)
    if args.command is not None and not re.fullmatch(
        r"(?:CONFIG|INFO|EEPROM)-READ|(?:ADDR|ROM-READ) [0-9A-Fa-f]{1,4}|"
        r"ARM-(?:EEPROM-WRITE|EEPROM-ERASE|CONFIG-ERASE|ROM-ERASE|INFO-WRITE|CONFIG-WRITE)|"
        r"ARM-ROM-WORD [0-9A-Fa-f]{1,4} [0-9A-Fa-f]{1,4}", args.command
    ):
        p.error("expected one complete supported command")
    rollback = args.rollback
    rom_job = args.write or rollback
    if rom_job:
        required = (PRESERVE_STOCK if args.preserve_current_eeprom else ROLLBACK) if rollback else (PRESERVE if args.preserve_current_eeprom else TOKEN)
        if args.arm != required or not args.from_sha or not args.log or args.log.exists():
            p.error(f"requires --arm {required}, --from-sha and a fresh --log")
    elif args.arm is not None:
        p.error("--arm is only valid with --write or --rollback")
    preserve = args.preserve_current_eeprom
    if preserve:
        if not (rom_job or args.validate or args.listen):
            p.error("--preserve-current-eeprom is only for selected ROM, rollback or offline validation")
        if not args.current_a or not args.current_b:
            p.error("preserve mode requires --current-a and --current-b")
        if not args.validate and (not args.log or args.log.exists()):
            p.error("preserve mode requires a new --log path")
    elif args.current_a or args.current_b:
        p.error("--current-a and --current-b require --preserve-current-eeprom")
    full_job = rom_job or args.listen
    needs_arm = rom_job or bool(args.command and args.command.startswith("ARM-"))
    if full_job or args.validate or needs_arm or args.upload:
        if not args.source or not args.sha:
            p.error("--source and --sha are required for upload, write, rollback, listen or validate")
    if rom_job and (args.sha.lower() == STOCK_HASH) != rollback:
        p.error("stock requires --rollback and an exact stock backup")
    if needs_arm and not rom_job and args.sha.lower() != STOCK_HASH:
        p.error("standalone maintenance requires the verified stock profile, not a candidate")
    if args.rom_out and cmd not in ("R", "G"):
        p.error("--rom-out requires --read R or G")
    if args.eeprom_out and cmd not in ("Q", "E", "EEPROM-READ"):
        p.error("--eeprom-out requires an EEPROM read")
    try:
        if cmd in ("R", "G"):
            if args.source and not args.sha:
                p.error("use --sha to pin the expected ROM when providing --source")
            if args.sha:
                hash_pin(args.sha)
        selected = validate(args.source, args.sha, args.stock) if args.source and args.sha else None
        current_sha = None
        if preserve:
            current_sha = preserve_inputs(args.eeprom, args.current_a, args.current_b)
        elif needs_arm or args.validate:
            eeprom(args.eeprom)
        if args.from_sha:
            hash_pin(args.from_sha)
    except (OSError, ValueError) as exc:
        p.error(str(exc))
    if args.validate:
        print(f"VALIDATED 4096 bytes / 2048 14-bit words SHA256 {args.sha.lower()}")
        print(f"STOCK ISR/DIMMER AND REVIEWED LAYOUT INTACT; RAW EEPROM BACKUP SHA256 {EEPROM_HASH}")
        if preserve:
            print("TWO CURRENT CAPTURES MATCH; ONLY 0040 DIFFERS; EEPROM READ-ONLY")
        return
    from serial import Serial
    from serial.tools.list_ports import comports
    ports = [port for port in comports() if (port.vid, port.pid, port.serial_number) == (0x1209, 1, "J2ID01")]
    if len(ports) != 1:
        p.error(f"expected exactly one Pico writer, found {len(ports)}")
    collector = Collector(selected, args.sha, args.from_sha, current_sha=current_sha) if full_job else None
    if preserve or rom_job:
        with args.log.open("x", encoding="ascii") as log:
            log.write(f"USBROM target {args.sha} prior {args.from_sha} EEPROM {current_sha or EEPROM_HASH}\n")
    end = time.monotonic() + args.seconds
    sent = False
    capture = Capture()
    log_file = args.log.open("a", encoding="ascii") if args.log else nullcontext()
    with log_file as log, Serial(ports[0].device, 115200, timeout=2, write_timeout=3) as serial:
        if not args.listen:
            serial.reset_input_buffer()
        if cmd and not needs_arm:
            serial.write(cmd.encode("ascii") + b"\n")
            serial.flush()
            sent = True
        def responses():
            for line in serial_lines(serial, end):
                if log is not None:
                    log.write(line + "\n")
                if not line.startswith("ACK ") and (log is None or not line.startswith("PULSE ")):
                    print(line, flush=True)
                if line.startswith("STOP"):
                    raise ValueError(line)
                yield line
        lines = responses()
        for line in lines:
            if (needs_arm or args.upload) and not sent:
                if line.startswith("READY"):
                    ready_hash(line)
                    if args.upload or rom_job:
                        upload_image(serial, lines, selected, args.sha, args.from_sha, args.arm)
                        if args.upload:
                            return
                    else:
                        send_frame(serial, cmd)
                    sent = True
                continue
            if collector is not None:
                collector.feed(line)
                if collector.done:
                    collector.finish()
                    return
                continue
            capture.feed(line)
            if (line.startswith("DONE") or (line.startswith("RAIL MV ") and cmd == "S")
                    or (line.startswith("RESET -") and cmd == "X")):
                capture.finish(cmd, args.rom_out, args.eeprom_out, args.sha)
                return
    p.error("timed out; no automatic retry")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as exc:
        print(exc, file=sys.stderr)
        sys.exit(1)
