import argparse
from collections import defaultdict
import hashlib
from pathlib import Path
import struct
import sys
import time

from image_validation import CONFIG, EEPROM_HASH, INFO, eeprom, hash_pin, validate

TOKEN = b"ARM-SELECTED-ROM"
DONE = "DONE - selected ROM verified; config/info/EEPROM unchanged"

def ready_hash(line, expected):
    if not line.startswith("READY - selected ROM writer SHA256 "):
        raise ValueError("wrong UF2; selected writer READY/hash not present; ARM not sent")
    parts = line.split()
    if len(parts) < 7 or len(parts[6]) != 64 or any(c not in "0123456789abcdefABCDEF" for c in parts[6]):
        raise ValueError("invalid loaded UF2 hash; ARM not sent")
    if parts[6].lower() != expected.lower():
        raise ValueError("loaded UF2 selected hash differs from --sha; ARM not sent")
    return parts[6].lower()


def ready_expected(command, sha, selected_sha):
    if command == "ARM-STOCK-ROLLBACK":
        if not selected_sha:
            raise ValueError("--selected-sha is required for rollback to verify the canonical UF2 READY hash")
        return selected_sha
    if selected_sha and selected_sha.lower() != sha.lower():
        raise ValueError("--selected-sha must not override --sha for ordinary writes")
    return sha


def arm_for_ready(serial, line, command, sha, selected_sha=None):
    ready_hash(line, ready_expected(command, sha, selected_sha))
    serial.write(command.encode("ascii") + b"\n")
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


class Collector:
    def __init__(self, selected, sha, from_sha=None, stock_sha=None):
        self.selected = selected
        self.sha = sha.lower()
        self.from_sha = hash_pin(from_sha) if from_sha else None
        self.stock_sha = hash_pin(stock_sha) if stock_sha else None
        self.events = defaultdict(list)
        self.pulses = set()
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
        elif line.startswith("PULSE "):
            _, index, before, after = line.split()
            index = int(index, 16)
            if index in self.pulses or not (3000 <= int(before, 16) <= 3600 and 3000 <= int(after, 16) <= 3600):
                raise ValueError("invalid or repeated pulse diagnostics")
            self.pulses.add(index)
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
        if kinds[0] == 5 and self.rom_hash(0x10) != self.from_sha:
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
        if self.pulses != set(range(expected)):
            raise ValueError(f"expected {expected} contiguous pulses, got {len(self.pulses)}")


def main():
    p = argparse.ArgumentParser(description="Private selected ROM collector; never automatically retries")
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--validate", action="store_true", help="offline validation only; no serial access")
    mode.add_argument("--listen", action="store_true", help="listen without sending ARM")
    mode.add_argument("--write", action="store_true", help="send the explicit ARM token to the Pico")
    mode.add_argument("--read", choices=["S", "Q", "G", "I", "C", "L", "E", "R"], help="read/status without ARM")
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
    if args.write or args.validate or (args.command and args.command.startswith("ARM-")):
        if not args.source or not args.sha:
            p.error("--source and --sha are required for write, validate or explicit command")
    if args.write and not args.stock:
        p.error("--stock external backup is required before ARM for full-image writes")
    if args.command == "ARM-STOCK-ROLLBACK" and not args.selected_sha:
        p.error("--selected-sha is required for rollback to verify the canonical UF2 READY hash")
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
    collector = Collector(selected, args.sha, args.from_sha, stock_sha) if args.sha and selected else None
    end = time.monotonic() + args.seconds
    sent = False
    rom = {}
    ee = {}
    with Serial(ports[0].device, 115200, timeout=2) as serial:
        serial.reset_input_buffer()
        if args.read or args.status or (args.command and not args.command.startswith("ARM-")):
            data = args.command or args.read or "S"
            serial.write(data.encode("ascii") + b"\n")
            serial.flush()
            sent = True
        while time.monotonic() < end:
            line = serial.readline().decode("ascii", errors="replace").strip()
            if not line:
                continue
            print(line, flush=True)
            if args.log:
                with args.log.open("a", encoding="ascii") as log:
                    log.write(line + "\n")
            if args.write and not sent:
                if line.startswith("READY - selected ROM writer SHA256 "):
                    ready_hash(line, ready_expected("ARM-SELECTED-ROM", args.sha, args.selected_sha))
                    serial.write(TOKEN)
                    serial.flush()
                    sent = True
                    continue
                if line.startswith("READY"):
                    raise ValueError("wrong UF2; selected writer READY/hash not present; ARM not sent")
                if line.startswith("STOP"):
                    raise ValueError(line)
                continue
            if args.read or args.status or args.command:
                if args.command and args.command.startswith("ARM-") and not sent:
                    if line.startswith("READY"):
                        arm_for_ready(serial, line, args.command, args.sha, args.selected_sha)
                        sent = True
                    elif line.startswith("STOP"):
                        raise ValueError(line)
                    continue
                if line.startswith("STOP"):
                    raise ValueError(line)
                read_regions(line, rom, ee)
                if line.startswith("DONE") or (line.startswith("RAIL MV ") and (args.read == "S" or args.status)):
                    if args.rom_out and len(rom) == 2048 and set(rom) == set(range(2048)):
                        args.rom_out.write_bytes(struct.pack("<2048H", *(rom[i] for i in range(2048))))
                    if args.eeprom_out and len(ee) == 128 and set(ee) == set(range(128)):
                        args.eeprom_out.write_bytes(bytes(ee[i] for i in range(128)))
                    if args.rom_out and not (len(rom) == 2048): raise ValueError("ROM output requested but capture incomplete")
                    if args.eeprom_out and not (len(ee) == 128): raise ValueError("EEPROM output requested but capture incomplete")
                    return
                continue
            collector.feed(line)
            if collector.done:
                collector.finish()
                return
    p.error("timed out; no automatic retry")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as exc:
        print(exc, file=sys.stderr)
        sys.exit(1)
