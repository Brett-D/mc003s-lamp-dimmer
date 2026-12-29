import hashlib
from pathlib import Path
import struct

CONFIG = (0x1000, 0x2000, 0, 1, 2, 3, 4, 0x52)
INFO = (0, 0, 0, 0, 0, 0, 0, 0, 0x0fa0, 0, 0x0019, 0, 0, 0x00aa, 4, 1)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def synthetic_stock():
    words = [0] * 2048
    words[0], words[4] = 0x180a, 1
    return struct.pack("<2048H", *words)


def synthetic_prior():
    words = list(struct.unpack("<2048H", synthetic_stock()))
    words[0x232] = 0x1234
    return struct.pack("<2048H", *words)


STOCK_HASH = sha(synthetic_stock())
KNOWN_PRIOR_HASH = sha(synthetic_prior())
EEPROM_HASH = sha(b"\xff" * 128)


def hash_pin(value):
    if len(value) != 64 or any(c not in "0123456789abcdefABCDEF" for c in value):
        raise ValueError("SHA-256 must contain 64 hexadecimal digits")
    return value.lower()


def validate(path, expected, stock_path=None):
    expected = hash_pin(expected)
    data = Path(path).read_bytes()
    if len(data) != 4096:
        raise ValueError(f"selected image must be exactly 4096 bytes, got {len(data)}")
    if sha(data) != expected:
        raise ValueError(f"selected SHA-256 differs: {sha(data)}")
    selected = struct.unpack("<2048H", data)
    if any(word > 0x3FFF for word in selected):
        raise ValueError("selected image has non-14-bit words")
    if stock_path is not None:
        stock = Path(stock_path).read_bytes()
        if len(stock) != 4096 or any(w > 0x3fff for (w,) in struct.iter_unpack("<H", stock)):
            raise ValueError("stock backup must contain 2048 14-bit words")
    return selected


def eeprom(path):
    data = Path(path).read_bytes()
    if len(data) != 128:
        raise ValueError("raw EEPROM backup must be 128 bytes")
    return data
