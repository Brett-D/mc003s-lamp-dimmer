import argparse
from collections import defaultdict
import hashlib
from pathlib import Path
import re
import struct
import sys
import time

def serial_lines(serial, deadline):
    pending = bytearray()
    while time.monotonic() < deadline:
        if hasattr(serial, "read") and not hasattr(serial, "readline"):
            chunk = serial.read(8192)
        elif hasattr(serial, "in_waiting"):
            chunk = serial.read(min(serial.in_waiting or 1, 8192))
        else:
            chunk = serial.readline()
        if not chunk: continue
        pending.extend(chunk)
        rows = pending.split(b"\n")
        pending = rows.pop()
        for row in rows:
            line = row.decode("ascii", errors="backslashreplace").strip()
            if line: yield line
        if len(pending) > 8192: raise ValueError("serial stream has no line boundary; do not re-arm")
    if pending: raise ValueError("timeout with an incomplete serial frame; do not re-arm")

from image_validation import CONFIG, EEPROM_HASH, INFO, eeprom, hash_pin, validate

TOKEN = b"ARM-SELECTED-ROM"
ROLLBACK = "ARM-STOCK-ROLLBACK"
DONE = "DONE - selected ROM verified; config/info/EEPROM unchanged"

def ready_hash(line, expected):
    if not line.startswith("READY - selected ROM writer SHA256 "):
        raise ValueError("wrong UF2; selected writer READY/hash not present; ARM not sent")
    parts = line.split()
    if len(parts) < 7 or len(parts[6]) != 64 or any(c not in "0123456789abcdefABCDEF" for c in parts[6]):
        raise ValueError("invalid loaded UF2 hash; ARM not sent")
    if len(parts) >= 11 and parts[7:10] == ["UNIFIED", "v1.0.1;", "FW"]:
        if not re.fullmatch(r"[0-9a-fA-F]{64};", parts[10]):
            raise ValueError("invalid unified firmware fingerprint")
    if parts[6].lower() != expected.lower():
        raise ValueError("loaded UF2 selected hash differs from --sha; ARM not sent")
    return parts[6].lower()


def ready_expected(command, sha, selected_sha):
    if command == "ARM-STOCK-ROLLBACK":
        if not selected_sha:
            raise ValueError("--selected-sha is required for rollback to verify the canonical UF2 READY hash")
        return selected_sha
    if selected_sha is not None:
        raise ValueError("--selected-sha is only valid for stock rollback")
    return sha


def arm_for_ready(serial, line, command, sha, selected_sha=None):
    token = command.decode("ascii") if isinstance(command, bytes) else command
    ready_hash(line, ready_expected(token, sha, selected_sha))
    serial.write((command if isinstance(command, bytes) else command.encode("ascii")) + b"\n")
    serial.flush()


def read_regions(line, rom, ee):
    if not line.startswith(("ROM ", "EEPROM ", "Q EEPROM ")):
        return
    parts = line.split()
    if parts[:2] == ["ROM", "HASH"]:
        return
    if line.startswith("Q EEPROM "):
        key = "eeprom"; offset = int(parts[2], 16); vals = [int(v, 16) for v in parts[3:]]
    else:
        key = "rom" if parts[0] == "ROM" else "eeprom"; offset = int(parts[1], 16); vals = [int(v, 16) for v in parts[2:]]
    target = rom if key == "rom" else ee
    for i,v in enumerate(vals):
        if v > (0x3fff if key == "rom" else 0xff): raise ValueError("invalid 14-bit ROM or 8-bit EEPROM data")
        if offset+i in target and target[offset+i] != v: raise ValueError("repeated address differs")
        target[offset+i] = v


class Capture:
    def __init__(self):
        self.rom = {}; self.digest = {}; self.eeprom = {}; self.fields = {}; self.invalid = False

    def feed(self, line):
        parts = line.split()
        if line.startswith("ROM HASH "):
            if len(parts) != 5 or not all(re.fullmatch(r"[0-9a-fA-F]{4}", x) for x in parts[2:]):
                raise ValueError("malformed ROM hash")
            index = int(parts[2], 16)
            if index >= 8 or index in self.digest: raise ValueError("duplicate or out-of-range ROM hash index")
            self.digest[index] = bytes.fromhex(parts[3] + parts[4])
        elif line.startswith(("ROM ", "EEPROM ", "Q EEPROM ")):
            is_rom = parts[0] == "ROM"
            target, size, limit = (self.rom, 2048, 0x3fff) if is_rom else (self.eeprom, 128, 0xff)
            data = parts[2:] if parts[0] == "Q" else parts[1:]
            if len(data) < 2: raise ValueError("empty read data")
            start = int(data[0], 16)
            for index, text in enumerate(data[1:], start):
                value = int(text, 16)
                if not 0 <= index < size or index in target or not 0 <= value <= limit: self.invalid = True
                else: target[index] = value
        else:
            for prefix in ("ID ", "Q ID ", "Q VALID ", "CFG RAW ", "CFG TRIM ", "INFO 0068 ", "INFO 0070 "):
                if line.startswith(prefix):
                    if prefix in self.fields: raise ValueError("repeated read diagnostics")
                    self.fields[prefix] = tuple(int(w, 16) for w in line[len(prefix):].split())
                    break
            if line.startswith("READ KEY "):
                values = tuple(int(w, 16) for w in line[len("READ KEY "):].split())
                if len(values) != 4 or values[3] != values[1] ^ values[2]: raise ValueError("invalid key diagnostic")
                self.fields["READ KEY "] = values

    def finish(self, mode, rom_out=None, eeprom_out=None):
        if self.invalid: raise ValueError("invalid or duplicate ROM/EEPROM data")
        if mode in ("I", "Q") and self.fields.get("Q ID " if mode == "Q" else "ID ") != (0x3F1A, 1):
            raise ValueError("missing or invalid receiver ID")
        if mode == "Q" and self.fields.get("Q VALID ") != (1, 1, 1, 1): raise ValueError("quick read validation failed")
        if mode in ("C", "CONFIG-READ"):
            alternate = list(CONFIG); alternate[1] ^= 1
            if any(self.fields.get(k) not in (CONFIG, tuple(alternate)) for k in ("CFG RAW ", "CFG TRIM ")):
                raise ValueError("missing or invalid receiver config")
        if mode in ("L", "INFO-READ") and self.fields.get("INFO 0068 ", ()) + self.fields.get("INFO 0070 ", ()) != INFO:
            raise ValueError("missing or invalid info/trim row")
        if mode in ("R", "G") or rom_out:
            if len(self.rom) != 2048 or len(self.digest) != 8: raise ValueError("incomplete ROM or ROM hash")
            raw = struct.pack("<2048H", *(self.rom[i] for i in range(2048)))
            if hashlib.sha256(raw).digest() != b"".join(self.digest[i] for i in range(8)): raise ValueError("ROM readback hash mismatch")
            if all(v == 0x3fff for v in self.rom.values()): raise ValueError("all-high ROM read; no valid receiver response")
        if mode in ("Q", "E", "EEPROM-READ") or eeprom_out:
            if len(self.eeprom) != 128: raise ValueError("incomplete EEPROM")
        if rom_out:
            with rom_out.open("xb") as output: output.write(raw)
        if eeprom_out:
            with eeprom_out.open("xb") as output: output.write(bytes(self.eeprom[i] for i in range(128)))


class Collector:
    def __init__(self, selected, sha, from_sha=None, stock_sha=None, rollback_source=None):
        self.selected = selected
        self.sha = sha.lower()
        self.from_sha = hash_pin(from_sha) if from_sha else None
        self.stock_sha = hash_pin(stock_sha) if stock_sha else None
        self.rollback_source = hash_pin(rollback_source) if rollback_source else None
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
            match = re.fullmatch(r"PULSE ([0-9a-fA-F]{4}) ([0-9a-fA-F]{4}) ([0-9a-fA-F]{4})", line)
            if not match: self.bad_pulses += 1; return
            index, before, after = (int(v, 16) for v in match.groups())
            if index in self.pulses or not (3000 <= before <= 3600 and 3000 <= after <= 3600): self.bad_pulses += 1
            else: self.pulses.add(index)
        elif line.startswith("STOP"):
            raise ValueError(line)
        elif line.startswith("DONE"):
            if line != DONE:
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

    def rom_hash(self, phase):
        digest = b""
        for i in range(8):
            values = self.events.get(("HASH", 0x100 + phase * 0x10 + i), [])
            if len(values) != 1 or len(values[0]) != 2:
                raise ValueError(f"ROM hash {phase:04X} missing or repeated")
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
        if kinds[0] == 3 and self.rom_hash(0x10) != self.stock_sha:
            raise ValueError("preflight stock ROM hash mismatch")
        if kinds[0] == 5 and self.rom_hash(0x10) not in (self.from_sha, self.rollback_source):
            raise ValueError("preflight known-prior ROM hash mismatch")
        if kinds[0] == 1 and self.rom_hash(0x10) != hashlib.sha256(bytes(4096)).hexdigest():
            raise ValueError("preflight blank ROM hash mismatch")
        if self.rom_hash(0x10) != self.rom_hash(0x11):
            raise ValueError("preflight ROM hashes differ")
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
        if self.bad_pulses or self.pulses != set(range(expected)):
            raise ValueError(f"target readback verified; incomplete pulse telemetry: {len(self.pulses)}/{expected} valid, {self.bad_pulses} malformed/invalid/duplicate; do not re-arm")


def main():
    p = argparse.ArgumentParser(description="Private selected ROM collector; never automatically retries")
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--validate", action="store_true", help="offline validation only; no serial access")
    mode.add_argument("--listen", action="store_true", help="listen without sending ARM")
    mode.add_argument("--write", action="store_true", help="send the explicit ARM token to the Pico")
    mode.add_argument("--read", choices=["S", "Q", "G", "I", "C", "L", "E", "R", "X"], help="read/status/reset without ARM")
    mode.add_argument("--status", action="store_true", help="alias for --read S")
    mode.add_argument("--command", help="explicit operation: ADDR 0123, ROM-READ 0123, ARM-ROM-WORD 0123 001A, etc.")
    p.add_argument("--source", type=Path)
    p.add_argument("--sha")
    p.add_argument("--selected-sha", help="for rollback: exact embedded candidate hash to verify READY")
    p.add_argument("--from-sha", help="additional explicitly trusted current ROM hash")
    p.add_argument("--stock", type=Path)
    p.add_argument("--eeprom", type=Path)
    p.add_argument("--log", type=Path)
    p.add_argument("--rom-out", type=Path)
    p.add_argument("--eeprom-out", type=Path)
    p.add_argument("--seconds", type=int, default=240)
    args = p.parse_args()
    cmd = args.command or args.read or ("S" if args.status else None)
    rollback = cmd == ROLLBACK
    full_job = args.write or cmd == TOKEN.decode() or rollback or args.listen
    needs_arm = args.write or bool(args.command and args.command.startswith("ARM-"))
    if full_job or args.validate or needs_arm:
        if not args.source or not args.sha:
            p.error("--source and --sha are required for write, validate or explicit command")
    if args.write and not args.stock:
        p.error("--stock external backup is required before ARM for full-image writes")
    if rollback and not args.selected_sha:
        p.error("--selected-sha is required for rollback to verify the canonical UF2 READY hash")
    if not rollback and args.selected_sha is not None:
        p.error("--selected-sha is only valid for stock rollback")
    if args.rom_out and cmd not in ("R", "G"):
        p.error("--rom-out requires --read R or G")
    if args.eeprom_out and cmd not in ("Q", "E", "EEPROM-READ"):
        p.error("--eeprom-out requires an EEPROM read")
    if args.selected_sha:
        hash_pin(args.selected_sha)
    if args.command and not (args.command.startswith("ARM-") or args.command.startswith(("ADDR ", "ROM-READ", "CONFIG-READ", "INFO-READ", "EEPROM-READ"))):
        p.error("use --read for single-letter modes or an explicit supported command")
    if args.command and args.command.startswith("ARM-") and args.command not in ("ARM-SELECTED-ROM", "ARM-STOCK-ROLLBACK", "ARM-EEPROM-WRITE", "ARM-EEPROM-ERASE", "ARM-CONFIG-ERASE", "ARM-ROM-ERASE", "ARM-INFO-WRITE", "ARM-CONFIG-WRITE") and not args.command.startswith("ARM-ROM-WORD "):
        p.error("unknown destructive ARM token")
    try:
        selected = validate(args.source, args.sha, args.stock) if args.source and args.sha else None
        if args.write or args.validate or (args.command and args.command.startswith("ARM-")):
            if not args.eeprom:
                raise ValueError("--eeprom external 128-byte backup is required")
            eeprom(args.eeprom)
        if args.from_sha:
            hash_pin(args.from_sha)
    except (OSError, ValueError) as exc:
        p.error(str(exc))
    if args.validate:
        print(f"VALIDATED 4096 bytes / 2048 14-bit words SHA256 {args.sha.lower()}")
        print("INPUT VALIDATED; raw EEPROM backup supplied externally")
        return
    from serial import Serial
    from serial.tools.list_ports import comports
    ports = [port for port in comports() if (port.vid, port.pid, port.serial_number) == (0x1209, 1, "J2ID01")]
    if len(ports) != 1:
        p.error(f"expected exactly one Pico writer, found {len(ports)}")
    stock_sha = hashlib.sha256(args.stock.read_bytes()).hexdigest() if args.stock else None
    collector = Collector(selected, args.sha, args.from_sha, stock_sha, args.selected_sha) if full_job and args.sha and selected else None
    end = time.monotonic() + args.seconds
    sent = False
    rom = {}
    ee = {}
    capture = Capture()
    with Serial(ports[0].device, 115200, timeout=2) as serial:
        if not args.listen:
            serial.reset_input_buffer()
        if cmd and not needs_arm:
            data = cmd
            serial.write(data.encode("ascii") + b"\n")
            serial.flush()
            sent = True
        for line in serial_lines(serial, end):
            print(line, flush=True)
            if args.log:
                with args.log.open("a", encoding="ascii") as log:
                    log.write(line + "\n")
            if line.startswith("STOP"): raise ValueError(line)
            if args.rom_out and args.rom_out.exists():
                raise ValueError("ROM output already exists")
            if args.eeprom_out and args.eeprom_out.exists():
                raise ValueError("EEPROM output already exists")
            if needs_arm and not sent:
                if line.startswith("READY"):
                    arm_for_ready(serial, line, cmd or TOKEN, args.sha, args.selected_sha)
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
                capture.finish(cmd, args.rom_out, args.eeprom_out)
                return
    p.error("timed out; no automatic retry")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as exc:
        print(exc, file=sys.stderr)
        sys.exit(1)
