import struct
import tempfile
import unittest
import zlib
from pathlib import Path

import programmer
import ram_uf2


class ProgrammerTests(unittest.TestCase):
    def test_data_crc_and_offsets(self):
        data = b"synthetic"
        line = f"DATA ROM 0010 {data.hex()} {zlib.crc32(data):08X}".encode()
        self.assertEqual(programmer.parse_data(line, "ROM", 16), data)
        with self.assertRaises(ValueError):
            programmer.parse_data(line, "ROM", 0)
        with self.assertRaises(ValueError):
            programmer.parse_data(line.replace(b"7379", b"7378"), "ROM", 16)

    def test_trim_and_invalid_words(self):
        config = [1] * 8
        config[2] = 0x0400
        config[7] = 0x0400
        data = struct.pack("<8H", *config)
        self.assertEqual(programmer.trim(data), 0x0400)
        self.assertFalse(programmer.protection(data))
        config[7] |= 2
        self.assertTrue(programmer.protection(struct.pack("<8H", *config)))
        self.assertIsNone(programmer.protection(bytes(16)))
        config[7] &= ~2
        config[7] = 0x0800
        with self.assertRaises(ValueError):
            programmer.trim(struct.pack("<8H", *config))
        with self.assertRaises(ValueError):
            programmer.check_region("ROM", b"\xff\xff" * 2048)

    def test_backup_refuses_overwrite_and_has_no_embedded_data(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            images = {r: bytes(n) for r, n in programmer.REGIONS.items()}
            programmer.save_backup(path, images)
            with self.assertRaises(ValueError):
                programmer.save_backup(path, images)
            programmer.save_backup(path, images, force=True)
            self.assertEqual(programmer.read_backup(path), images)

    def test_uf2_uses_sram_and_rejects_wrong_target(self):
        elf = bytearray(0x400)
        elf[:7] = b"\x7fELF\x01\x01\x01"
        struct.pack_into("<H", elf, 18, 40)
        struct.pack_into("<I", elf, 24, 0x20000101)
        struct.pack_into("<I", elf, 28, 52)
        struct.pack_into("<HH", elf, 42, 32, 1)
        struct.pack_into("<8I", elf, 52, 1, 0x100, 0x20000100, 0x20000100, 8, 8, 0, 4)
        struct.pack_into("<II", elf, 0x100, 0x20040000, 0x20000101)
        result = ram_uf2.image(elf)
        self.assertEqual(len(result), 512 * 2)
        self.assertEqual(struct.unpack_from("<I", result, 12)[0], 0x20000000)
        self.assertEqual(struct.unpack_from("<I", result, 512 + 12)[0], 0x20000100)
        struct.pack_into("<I", elf, 52 + 12, 0x10000000)
        with self.assertRaises(ValueError):
            ram_uf2.image(elf)


if __name__ == "__main__":
    unittest.main()
