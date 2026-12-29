import argparse
import hashlib
import os
import struct
import sys
import tempfile
import time
import zlib
from pathlib import Path


REGIONS = {"ID": 2, "CONFIG": 16, "INFO": 32, "ROM": 4096, "EEPROM": 128}
FILES = {"ID": "id.bin", "CONFIG": "config.bin", "INFO": "info.bin",
         "ROM": "rom.bin", "EEPROM": "eeprom.bin"}
FLAGS = {"config": 1, "info": 2, "rom": 4, "eeprom": 8}
JOBS = {"restore": "ARM-RESTORE", "erase-rom": "ARM-ERASE-ROM",
        "erase-page": "ARM-ERASE-PAGE", "erase-eeprom": "ARM-ERASE-EEPROM",
        "info-recover": "ARM-INFO-RECOVER", "config-only": "ARM-CONFIG-ONLY",
        "eeprom-write": "ARM-EEPROM-WRITE", "eeprom-recover": "ARM-EEPROM-RECOVER"}


def trim(config):
    words = struct.unpack("<8H", config)
    if words == (0,) * 8 or words == (0x3fff,) * 8:
        return None
    if any(w > 0x3fff for w in words) or words[2] & 0x1e00 != words[7] & 0x1e00:
        raise ValueError("invalid config or conflicting trim fields")
    return words[2] & 0x1e00


def protection(config):
    words = struct.unpack("<8H", config)
    if words == (0,) * 8 or words == (0x3fff,) * 8 or any(w > 0x3fff for w in words):
        return None
    return bool(words[7] & 2)


def check_region(region, data):
    if len(data) != REGIONS[region]:
        raise ValueError(f"{region}: expected {REGIONS[region]} bytes, got {len(data)}")
    if region == "EEPROM":
        return
    if region == "ROM" and any(w > 0x3fff for (w,) in struct.iter_unpack("<H", data)):
        raise ValueError("ROM contains non-14-bit data")
    if region in ("CONFIG", "INFO") and any(w > 0x3fff for (w,) in struct.iter_unpack("<H", data)):
        raise ValueError(f"{region} contains non-14-bit data")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def read_backup(path, allow_blank=()):
    images = {}
    for region, name in FILES.items():
        data = (path / name).read_bytes()
        check_region(region, data)
        images[region] = data
    t = trim(images["CONFIG"])
    info = struct.unpack("<16H", images["INFO"])
    if t is not None and info[11] != t and not (not any(info) and "info" in allow_blank):
        raise ValueError("backup info trim does not match config")
    return images


def load_image(path, region):
    data = path.read_bytes()
    check_region(region, data)
    return data


def save_backup(path, images, force=False):
    if path.exists() and not path.is_dir():
        raise ValueError("output must be a directory")
    if path.exists() and not force and any((path / n).exists() for n in FILES.values()):
        raise ValueError("backup files already exist; use --force only when replacement is intentional")
    path.mkdir(parents=True, exist_ok=True)
    for region, name in FILES.items():
        fd, tmp = tempfile.mkstemp(dir=path, prefix=".backup-")
        try:
            with os.fdopen(fd, "wb") as out:
                out.write(images[region])
            os.replace(tmp, path / name)
        finally:
            if os.path.exists(tmp):
                os.unlink(tmp)


def line_crc(data):
    return zlib.crc32(data) & 0xffffffff


def split_words(line):
    return line.decode("ascii").strip().split(" ")


def parse_data(line, region, offset):
    fields = split_words(line)
    if len(fields) != 5 or fields[:2] != ["DATA", region]:
        raise ValueError(f"unexpected data line: {line!r}")
    if int(fields[2], 16) != offset:
        raise ValueError(f"unexpected {region} offset: {fields[2]}")
    data = bytes.fromhex(fields[3])
    if int(fields[4], 16) != line_crc(data):
        raise ValueError(f"{region} CRC mismatch at {offset}")
    return data


class Link:
    def __init__(self, port, log):
        import serial
        from serial.tools.list_ports import comports
        if port is None:
            ports = [p for p in comports() if (p.vid, p.pid) == (0x2e8a, 0x000a)
                     and p.serial_number == "WL2610-PICO"]
            if len(ports) != 1:
                raise ValueError("specify --port; expected exactly one WL2610 Pico")
            port = ports[0].device
        self.serial = serial.Serial(port, 115200, timeout=0.25)
        self.log = log
        self.serial.reset_input_buffer()

    def close(self):
        self.serial.close()

    def receive(self, timeout):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            line = self.serial.readline()
            if not line:
                continue
            if self.log:
                self.log.write(line.decode("ascii", errors="replace").rstrip() + "\n")
                self.log.flush()
            if not line.endswith(b"\n"):
                raise ValueError("serial framing lost (no newline)")
            if line.startswith(b"READY"):
                continue
            return line.rstrip(b"\r\n")
        raise ValueError("serial timeout")

    def send(self, text):
        self.serial.write(text.encode("ascii") + b"\n")
        self.serial.flush()

    def request(self, text, timeout=10):
        self.send(text)
        result = self.receive(timeout)
        if result != b"ACK":
            raise ValueError(result.decode("ascii", errors="replace"))

    def upload(self, key, data):
        for offset in range(0, len(data), 64):
            chunk = data[offset:offset + 64]
            self.request(f"SET {key} {offset:04X} {chunk.hex().upper()} {line_crc(chunk):08X}")

    def read(self, region, ascending=False):
        self.request("READ " + ("ROM-UP" if ascending else region), 15)
        data = bytearray()
        while len(data) < REGIONS[region]:
            chunk = parse_data(self.receive(15), region, len(data))
            if len(chunk) != min(64, REGIONS[region] - len(data)):
                raise ValueError(f"invalid {region} chunk length")
            data.extend(chunk)
        if self.receive(10) != b"DONE":
            raise ValueError("read did not finish")
        data = bytes(data)
        check_region(region, data)
        return data

    def arm(self, token):
        self.request(token, 120)
        while True:
            result = self.receive(120)
            if result.startswith(b"PULSES "):
                print(result.decode("ascii"), flush=True)
            elif result == b"DONE":
                return
            else:
                raise ValueError(result.decode("ascii", errors="replace"))


def ready(link):
    link.serial.write(b"")
    end = time.monotonic() + 10
    while time.monotonic() < end:
        line = link.serial.readline()
        if line.startswith(b"READY"):
            return
    raise ValueError("Pico did not report READY")


def capture(link, supplied_trim=None):
    images = {}
    if supplied_trim is not None:
        link.request(f"TRIM {supplied_trim:04X}")
    for region in REGIONS:
        if region == "INFO" and trim(images["CONFIG"]) is None and supplied_trim is None:
            raise ValueError("config is blank; supply external trim from this chip's backup")
        if region == "ROM":
            a = link.read(region)
            b = link.read(region, ascending=True)
        else:
            a = link.read(region)
            b = link.read(region)
        if a != b:
            raise ValueError(f"{region}: fresh reads disagree; nothing was written")
        images[region] = a
        print(f"{region} {digest(a)} (two fresh power sessions)", flush=True)
        if region == "CONFIG":
            p = protection(a)
            print("PROTECTION " + ("UNKNOWN" if p is None else "SET" if p else "CLEAR"), flush=True)
    t = trim(images["CONFIG"])
    if supplied_trim is not None and t is not None and t != supplied_trim:
        raise ValueError("supplied trim differs from config")
    if t is not None:
        info = struct.unpack("<16H", images["INFO"])
        if any(info) and info[11] != t:
            raise ValueError("info trim differs from config")
    return images


def prepare(link, args):
    backup = read_backup(args.backup, args.allow_blank)
    if args.trim is not None and trim(backup["CONFIG"]) not in (None, args.trim):
        raise ValueError("supplied trim differs from backup config")
    link.request("RESET")
    for region, data in backup.items():
        link.upload("BASE-" + region, data)
    link.request("HASH BASE-ROM " + digest(backup["ROM"]).upper())
    if args.trim is not None:
        link.request(f"TRIM {args.trim:04X}")
    flags = sum(FLAGS[k] for k in set(args.allow_blank))
    if args.allow_rom_erase_with_config:
        flags |= 16
    link.request(f"FLAGS {flags:02X}")
    overrides = {}
    if args.command == "restore":
        overrides = {"ROM": args.image, "CONFIG": args.config, "INFO": args.info, "EEPROM": args.eeprom}
    elif args.command == "eeprom-write" or args.command == "eeprom-recover":
        overrides = {"EEPROM": args.eeprom}
    elif args.command == "info-recover":
        overrides = {"INFO": args.info}
    elif args.command == "config-only":
        overrides = {"CONFIG": args.config}
    desired = {}
    for region, path in overrides.items():
        if path is not None:
            desired[region] = load_image(path, region)
    if args.command == "restore" and "ROM" not in desired:
        desired["ROM"] = backup["ROM"]
    for region, data in desired.items():
        link.upload("NEW-" + region, data)
        if region == "ROM":
            sha = digest(data)
            if args.expect_hash and args.expect_hash.lower() != sha:
                raise ValueError("image hash differs from --expect-hash")
            print(f"IMAGE SHA256 {sha}", flush=True)
            link.request("HASH NEW-ROM " + sha.upper())
    if args.expect_hash and "ROM" not in desired:
        raise ValueError("--expect-hash requires an image")
    return backup


def parse_args():
    p = argparse.ArgumentParser(description="WL2610 Pico read/restore; no hardware changes without explicit ARM token")
    p.add_argument("--port")
    p.add_argument("--log", type=Path)
    sub = p.add_subparsers(dest="command", required=True)
    read = sub.add_parser("read")
    read.add_argument("--output", type=Path, required=True)
    read.add_argument("--force", action="store_true")
    read.add_argument("--trim", type=lambda x: int(x, 16))
    verify = sub.add_parser("verify")
    verify.add_argument("--backup", type=Path, required=True)
    verify.add_argument("--trim", type=lambda x: int(x, 16))
    for name in JOBS:
        q = sub.add_parser(name)
        q.add_argument("--backup", type=Path, required=True)
        q.add_argument("--arm", choices=[JOBS[name]], required=True)
        q.add_argument("--allow-blank", action="append", choices=list(FLAGS), default=[])
        q.add_argument("--allow-rom-erase-with-config", action="store_true")
        q.add_argument("--trim", type=lambda x: int(x, 16))
        q.add_argument("--expect-hash")
        if name == "restore":
            q.add_argument("--image", type=Path)
            q.add_argument("--config", type=Path)
            q.add_argument("--info", type=Path)
            q.add_argument("--eeprom", type=Path)
        if name in ("eeprom-write", "eeprom-recover"):
            q.add_argument("--eeprom", type=Path)
        if name == "info-recover":
            q.add_argument("--info", type=Path)
        if name == "config-only":
            q.add_argument("--config", type=Path)
    return p.parse_args()


def main():
    args = parse_args()
    log = args.log.open("a", encoding="ascii") if args.log else None
    link = None
    try:
        link = Link(args.port, log)
        ready(link)
        if args.command == "read":
            if args.output.exists() and not args.force and any((args.output / n).exists() for n in FILES.values()):
                raise ValueError("backup files already exist; use --force only when replacement is intentional")
            images = capture(link, args.trim)
            save_backup(args.output, images, args.force)
        elif args.command == "verify":
            backup = read_backup(args.backup)
            images = capture(link, args.trim)
            if images != backup:
                raise ValueError("fresh verification differs from backup")
            print("VERIFIED - all regions match backup", flush=True)
        else:
            for name in ("image", "config", "info", "eeprom"):
                if not hasattr(args, name):
                    setattr(args, name, None)
            prepare(link, args)
            link.arm(args.arm)
            print("DONE - " + args.arm, flush=True)
    except (ValueError, OSError) as e:
        print(str(e), file=sys.stderr)
        return 1
    finally:
        if link:
            link.close()
        if log:
            log.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
