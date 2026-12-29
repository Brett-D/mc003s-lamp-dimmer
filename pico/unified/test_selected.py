import hashlib
from pathlib import Path
import struct
import tempfile
import unittest
from unittest import mock

from collect_selected_rom import Capture, Collector, DONE, TOKEN, arm_for_ready, main, read_regions, ready_expected, ready_hash, serial_lines
from image_validation import CONFIG, INFO, KNOWN_PRIOR_HASH, STOCK_HASH, validate, synthetic_stock
from ram_uf2 import package, uf2_blocks
from validate_uf2 import BASE, FAMILY, FLAGS, MAGIC0, MAGIC1, MAGIC_END, crc, validate as validate_uf2

HERE = Path(__file__).resolve().parent
TEMP = tempfile.TemporaryDirectory()
STOCK = Path(TEMP.name) / "synthetic-stock.fixture"
STOCK.write_bytes(synthetic_stock())


def words(line):
    return " ".join(f"{w:04X}" for w in line)


def feed(c, kind, phase, values):
    c.feed(f"FLASH PREF {kind} {phase:04X} {words(values)}")


def hash_feed(c, phase, digest):
    raw = bytes.fromhex(digest)
    for i in range(8):
        feed(c, "HASH", 0x100 + phase * 0x10 + i, struct.unpack(">HH", raw[i * 4:i * 4 + 4]))


def row(c, phase, values):
    feed(c, "INFO", phase, values[:8])
    feed(c, "INFO", phase + 8, values[8:])


def eeprom(c, phase):
    feed(c, "EEPROM", phase, (0, 0xFFFF, 0))


def pulses(c, n):
    for i in range(n):
        c.feed(f"PULSE {i:04X} 0C80 0C81")


class CollectorTests(unittest.TestCase):
    def setUp(self):
        self.stock = struct.unpack("<2048H", STOCK.read_bytes())
        self.selected = list(self.stock)
        for addr in (0x232, 0x3D2, 0x3DD, 0x3E2, 0x605):
            self.selected[addr] = 0x1E4E
        self.selected[0x64E] = 1
        self.selected[0x738] = 1
        self.selected[-1] = 1
        self.selected = tuple(self.selected)
        self.raw = struct.pack("<2048H", *self.selected)
        self.sha = hashlib.sha256(self.raw).hexdigest()

    def fixture(self, kind=3, cfg_restore=0, info_restore=False):
        c = Collector(self.selected, self.sha, KNOWN_PRIOR_HASH if kind == 5 else None, STOCK_HASH)
        initial = self.sha if kind == 2 else (STOCK_HASH if kind == 3 else KNOWN_PRIOR_HASH if kind == 5 else hashlib.sha256(bytes(4096)).hexdigest())
        for phase in (0x10, 0x11):
            feed(c, "ID", phase, (0x3F1A, 0x3F1A))
            feed(c, "CFG", phase, CONFIG)
            row(c, phase, INFO)
            eeprom(c, phase)
            feed(c, "ROM", phase, (kind, sum(v != 0 for v in self.selected) if kind == 1 else 0 if kind == 2 else 99))
            hash_feed(c, phase, initial)
        if kind in (3, 5):
            feed(c, "CFG", 0x30, (0,) * 8 if cfg_restore else CONFIG)
            row(c, 0x30, (0,) * 16 if info_restore else INFO)
            eeprom(c, 0x30)
            feed(c, "ROM", 0x30, (1, sum(v != 0 for v in self.selected)))
            hash_feed(c, 0x30, hashlib.sha256(bytes(4096)).hexdigest())
            feed(c, "CHECK", 0x30, (1, cfg_restore, 0))
        if info_restore:
            feed(c, "CHECK", 0x40, (2, 0, 0))
            row(c, 0x42, INFO)
        if kind == 2:
            feed(c, "CHECK", 0x50, (2, 0, 0))
        else:
            feed(c, "CHECK", 0x50, (3, cfg_restore, 0))
        feed(c, "ID", 0x60, (0x3F1A, 0x3F1A))
        feed(c, "CFG", 0x60, CONFIG)
        row(c, 0x60, INFO)
        eeprom(c, 0x60)
        feed(c, "ROM", 0x60, (2, 0))
        hash_feed(c, 0x60, self.sha)
        c.feed("FLASH STEP 0005")
        c.feed(DONE)
        return c

    def test_stock_intact_blank_config_info_and_safe_resume(self):
        n = sum(2 for v in self.selected if v) + 2
        for kind, cfg, info, expected in [(3, 0, False, n + 1), (3, 1, True, n + 1 + 8 + 32), (1, 0, False, n), (2, 0, False, 0), (5, 0, False, n + 1)]:
            c = self.fixture(kind, cfg, info)
            pulses(c, expected)
            c.finish()

    def test_mismatches_missing_pulses_and_no_retry(self):
        c = self.fixture()
        with self.assertRaises(ValueError):
            c.finish()
        c = self.fixture(2)
        c.feed("PULSE 0000 0C80 0C81")
        with self.assertRaises(ValueError):
            c.finish()
        c = self.fixture(2)
        with self.assertRaises(ValueError):
            c.feed("STOP - no retry")
        c = self.fixture(2)
        c.events[("EEPROM", 0x11)] = [(1, 0, 0)]
        with self.assertRaises(ValueError):
            c.finish()

    def test_selected_layout_hash_and_14_bit_validation(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "selected.bin"
            p.write_bytes(self.raw)
            self.assertEqual(validate(p, self.sha), self.selected)
            with self.assertRaises(ValueError):
                validate(p, "0" * 64)
            bad = bytearray(self.raw); bad[1] |= 0x80; p.write_bytes(bad)
            with self.assertRaises(ValueError):
                validate(p, hashlib.sha256(bad).hexdigest())
            bad = bytearray(self.raw); bad[8:10] = b"\x00\x00"; p.write_bytes(bad)
            self.assertEqual(validate(p, hashlib.sha256(bad).hexdigest()), struct.unpack("<2048H", bad))
            bad = bytearray(self.raw); bad[0x605 * 2:0x605 * 2 + 2] = b"\x00\x00"; p.write_bytes(bad)
            self.assertEqual(validate(p, hashlib.sha256(bad).hexdigest()), struct.unpack("<2048H", bad))
        self.assertEqual(TOKEN, b"ARM-SELECTED-ROM")

    def test_loaded_uf2_hash_is_checked_before_arm(self):
        line = f"READY - selected ROM writer SHA256 {self.sha} ARM-SELECTED-ROM only"
        self.assertEqual(ready_hash(line, self.sha), self.sha)
        with self.assertRaises(ValueError):
            ready_hash(line, "0" * 64)
        with self.assertRaises(ValueError):
            ready_hash("READY - flash finisher: ARM-FLASH-FINISH only", self.sha)

    def test_rollback_ready_uses_embedded_candidate_not_stock(self):
        line = f"READY - selected ROM writer SHA256 {self.sha} ARM-SELECTED-ROM only"
        self.assertEqual(ready_hash(line, ready_expected("ARM-STOCK-ROLLBACK", STOCK_HASH, self.sha)), self.sha)
        with self.assertRaises(ValueError):
            ready_hash(line, ready_expected("ARM-STOCK-ROLLBACK", STOCK_HASH, STOCK_HASH))
        with self.assertRaises(ValueError):
            ready_expected("ARM-STOCK-ROLLBACK", STOCK_HASH, None)
        with self.assertRaises(ValueError):
            ready_expected("ARM-SELECTED-ROM", self.sha, STOCK_HASH)
        self.assertEqual(ready_expected("ARM-SELECTED-ROM", self.sha, None), self.sha)

    def test_rom_hash_lines_do_not_get_parsed_as_rom_addresses(self):
        rom, ee = {}, {}
        read_regions("ROM HASH 0000 1234 5678", rom, ee)
        read_regions("ROM 0000 180A 0000", rom, ee)
        read_regions("Q EEPROM 0000 00FF 0000", rom, ee)
        self.assertEqual(rom, {0: 0x180a, 1: 0})
        self.assertEqual(ee, {0: 255, 1: 0})

    def test_indexed_rom_hash_complete_and_all_high_rejected(self):
        digest = hashlib.sha256(bytes(4096)).digest()
        def lines(values):
            for i in range(0, 2048, 32):
                yield "ROM " + f"{i:04X} " + " ".join(f"{w:04X}" for w in values[i:i+32])
            for i in range(8):
                yield f"ROM HASH {i:04X} {digest[i*4:i*4+4].hex()[:4]} {digest[i*4:i*4+4].hex()[4:]}"
        c = Capture()
        for line in lines([0] * 2048): c.feed(line)
        c.finish("R")
        c = Capture()
        for line in list(lines([0] * 2048))[:-1]: c.feed(line)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            c.finish("R")
        c = Capture()
        for line in lines([0x3fff] * 2048): c.feed(line)
        with self.assertRaises(ValueError):
            c.finish("R")

    def test_long_config_command_does_not_get_consumed_as_g(self):
        source = (HERE / "unified.rs").read_text()
        self.assertIn("Decoder::new()", source)

    def test_split_serial_frames_are_reassembled(self):
        import time
        class Serial:
            def __init__(self): self.chunks = iter([b"REA", b"DY - x\r", b"\nPULSE 000", b"0 0C80 0C81\n"])
            def read(self, size): return next(self.chunks, b"")
        self.assertEqual(list(serial_lines(Serial(), time.monotonic()+1)), ["READY - x", "PULSE 0000 0C80 0C81"])

    def test_rollback_host_dispatch_sends_arm_only_after_matching_ready(self):
        class Port:
            device = "FAKE"
            vid = 0x1209
            pid = 1
            serial_number = "J2ID01"
        class Serial:
            def __init__(self, sha):
                self.lines = [f"READY - selected ROM writer SHA256 {sha} ARM-SELECTED-ROM only".encode(), b"DONE - selected ROM verified; config/info/EEPROM unchanged"]
                self.writes = []
            def reset_input_buffer(self): pass
            def __enter__(self): return self
            def __exit__(self, *args): pass
            def readline(self): return self.lines.pop(0) + b"\n" if self.lines else b""
            def read(self, size): return self.readline()
            def write(self, value): self.writes.append(value)
            def flush(self): pass
        serial = Serial(self.sha)
        with tempfile.TemporaryDirectory() as tmp:
            ee = Path(tmp) / "eeprom.bin"
            ee.write_bytes(b"\xff" * 128)
            argv = ["collector", "--command", "ARM-STOCK-ROLLBACK", "--source", str(STOCK), "--sha", STOCK_HASH, "--selected-sha", self.sha, "--eeprom", str(ee)]
            with mock.patch("sys.argv", argv), mock.patch("serial.Serial", return_value=serial), mock.patch("serial.tools.list_ports.comports", return_value=[Port()]), mock.patch("builtins.print"):
                with mock.patch.object(Collector, "finish", return_value=None):
                    main()
        self.assertEqual(serial.writes, [b"ARM-STOCK-ROLLBACK\n"])
        serial = Serial(STOCK_HASH)
        with self.assertRaises(ValueError):
            arm_for_ready(serial, f"READY - selected ROM writer SHA256 {STOCK_HASH} ARM-SELECTED-ROM only", "ARM-STOCK-ROLLBACK", STOCK_HASH, self.sha)
        self.assertEqual(serial.writes, [])

    def test_rollback_waits_for_verified_readback_evidence(self):
        class Port:
            device = "FAKE"; vid = 0x1209; pid = 1; serial_number = "J2ID01"
        class Serial:
            def __init__(self, lines): self.lines = lines; self.writes = []
            def reset_input_buffer(self): pass
            def __enter__(self): return self
            def __exit__(self, *args): pass
            def readline(self): return self.lines.pop(0) + b"\n" if self.lines else b""
            def write(self, value): self.writes.append(value)
            def flush(self): pass
        with tempfile.TemporaryDirectory() as tmp:
            ee = Path(tmp) / "eeprom.bin"; ee.write_bytes(b"\xff" * 128)
            argv = ["collector", "--command", "ARM-STOCK-ROLLBACK", "--source", str(STOCK), "--sha", STOCK_HASH, "--selected-sha", self.sha, "--eeprom", str(ee)]
            serial = Serial([f"READY - selected ROM writer SHA256 {self.sha} ARM-SELECTED-ROM only".encode(), b"DONE - explicit operation complete"])
            with mock.patch("sys.argv", argv), mock.patch("serial.Serial", return_value=serial), mock.patch("serial.tools.list_ports.comports", return_value=[Port()]), mock.patch("builtins.print"):
                with self.assertRaises(ValueError):
                    main()
            self.assertEqual(serial.writes, [b"ARM-STOCK-ROLLBACK\n"])

    def test_flash_validator_rejects_missing_rp2040_family_flag(self):
        def block(index, flags):
            data = bytearray(256)
            if index == 0:
                data[0] = 1
                struct.pack_into("<I", data, 252, crc(data[:252]))
            elif index == 1:
                struct.pack_into("<II", data, 0, 0x20042000, 0x100001C1)
            return struct.pack("<8I", MAGIC0, MAGIC1, flags, BASE + index * 256, 256, index, 2, FAMILY) + data + bytes(220) + struct.pack("<I", MAGIC_END)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "flash.uf2"
            path.write_bytes(block(0, FLAGS) + block(1, FLAGS))
            self.assertEqual(validate_uf2(path), (2, 0x20042000, 0x100001C1))
            path.write_bytes(block(0, 0) + block(1, 0))
            with self.assertRaisesRegex(ValueError, "family flag"):
                validate_uf2(path)

    def test_flash_and_sram_blocks_both_set_family_id_present(self):
        for base in (0x10000000, 0x20000000):
            data = uf2_blocks(bytes(512), base, 2)
            for i in range(2):
                fields = struct.unpack_from("<8I", data, i * 512)
                self.assertEqual(fields[2], 0x2000)
                self.assertEqual(fields[3], base + i * 256)
                self.assertEqual(fields[7], 0xe48bff56)
                self.assertEqual(struct.unpack_from("<I", data, i * 512 + 508)[0], 0x0ab16f30)

    def test_flash_packager_preserves_boot2_and_sets_flags(self):
        with tempfile.TemporaryDirectory() as tmp:
            elf = bytearray(0x500)
            elf[:7] = b"\x7fELF\x01\x01\x01"
            struct.pack_into("<H", elf, 18, 40)
            struct.pack_into("<I", elf, 24, 0x10000101)
            struct.pack_into("<I", elf, 28, 52)
            struct.pack_into("<HH", elf, 42, 32, 1)
            struct.pack_into("<8I", elf, 52, 1, 0x100, 0x10000000, 0x10000000, 0x108, 0x108, 0, 4)
            elf[0x100:0x104] = b"BOOT"
            struct.pack_into("<II", elf, 0x200, 0x20042000, 0x10000101)
            crc = 0xffffffff
            for b in elf[0x100:0x1fc]:
                crc ^= b << 24
                for _ in range(8):
                    crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
            struct.pack_into("<I", elf, 0x1fc, crc)
            path = Path(tmp) / "synthetic.elf"
            path.write_bytes(elf)
            data, base, reset, count = package(path, flash=True)
            self.assertEqual((base, reset, count), (0x10000000, 0x10000101, 2))
            self.assertEqual(data[32:36], b"BOOT")
            for i in range(count):
                self.assertEqual(struct.unpack_from("<I", data, i * 512 + 8)[0], 0x2000)

    def test_stock_rollback_is_explicit_and_known_prior_is_hash_pinned(self):
        self.assertEqual(validate(STOCK, STOCK_HASH), self.stock)
        c = self.fixture(5)
        c.events[("HASH", 0x200)] = [(0, 0)]
        with self.assertRaises(ValueError):
            c.finish()
        c = Collector(self.selected, self.sha, "a" * 64)
        self.assertEqual(c.from_sha, "a" * 64)

    def test_staged_indication_layout_is_exact(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "staged.bin"
            selected = list(self.stock)
            for addr in (0x232, 0x3D2, 0x3DD, 0x3E2):
                selected[addr] = 0x1E4E
            selected[0x232] = 0x1F3B
            selected[0x4EC] = 0x1FFC
            selected[0x64E] = 1
            selected[0x749] = 1
            selected[0x7FC:] = [0x0374, 0x21EF, 0x1CED, 0x1D00]
            raw = struct.pack("<2048H", *selected); p.write_bytes(raw)
            self.assertEqual(validate(p, hashlib.sha256(raw).hexdigest()), tuple(selected))
            for addr, value in [(0x4EC, 0x1FFD), (0x605, 0x1E4E), (0x7FC, 0), (0x232, 0x1F49)]:
                bad = selected.copy(); bad[addr] = value; raw = struct.pack("<2048H", *bad); p.write_bytes(raw)
                self.assertEqual(validate(p, hashlib.sha256(raw).hexdigest()), tuple(bad))


if __name__ == "__main__":
    unittest.main()
