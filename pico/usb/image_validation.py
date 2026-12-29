import hashlib
from pathlib import Path
import struct

HERE = Path(__file__).resolve().parent
STOCK_HASH = "8590e0a2a90cfb35279c16948be1ffa4ff14579afe823f34b9c105061e8e2d29"
KNOWN_PRIOR_HASH = "b06d8726eb33366e82b6ce2ef15f75079c7e6511dbc4a8a01736cc2e63f4d4b8"
EEPROM_HASH = "e9175db65a9789096ca9cb5524d3abc2107df03e3c9ba3af1aca628f9c5d3bd2"
CONFIG = (0x1000, 0x2000, 0, 1, 2, 3, 4, 0x52)
INFO = (0,)*8 + (4000, 0, 25, 0, 0, 170, 4, 1)
HOOKS = (0x232, 0x3D2, 0x3DD, 0x3E2, 0x605, 0x4EC)
TAIL = (0x0374, 0x21EF, 0x1CED, 0x1D00)


def sha(data):
    return hashlib.sha256(data).hexdigest()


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
    stock_raw = Path(stock_path or HERE / "synthetic-stock.bin").read_bytes()
    if len(stock_raw) != 4096 or sha(stock_raw) != STOCK_HASH:
        raise ValueError("stock backup hash or size mismatch")
    stock = struct.unpack("<2048H", stock_raw)
    anchors = {0: 0x180A, 4: 0x00FE, 9: 0x1A96, 10: 0x1D92, 0x194: 0x3264, 0x1BA: 0x01C0,
               0x232: 0x2A83, 0x3D2: 0x01BC, 0x3DD: 0x217A, 0x3E2: 0x133F, 0x605: 0x290B, 0x4EC: 0x03F4}
    if any(stock[i] != w for i, w in anchors.items()) or any(stock[0x64E:]):
        raise ValueError("stock receiver layout mismatch")
    if expected == STOCK_HASH:
        if selected != stock:
            raise ValueError("stock rollback target differs from backup")
        return selected
    staged = selected[0x4EC] != stock[0x4EC]
    if staged and (selected[0x4EC] != 0x1FFC or selected[0x605] != stock[0x605] or selected[0x7FC:] != TAIL):
        raise ValueError("selected indication hook/tail does not match reviewed layout")
    for i in range(0x64E):
        if i in HOOKS:
            if staged and i in (0x4EC, 0x605):
                continue
            if not staged and i == 0x4EC:
                continue
            w = selected[i]
            upper = 0x749 if staged else 0x738
            if w >> 11 != 3 or not 0x64E <= (w & 0x7FF) < upper:
                raise ValueError(f"selected hook outside reviewed ROM at {i:04X}")
        elif selected[i] != stock[i]:
            raise ValueError(f"selected image changes stock ISR/dimmer or unreviewed ROM at {i:04X}")
    if not selected[0x64E] or not selected[0x749 if staged else 0x738]:
        raise ValueError("selected hook/UI is empty")
    return selected


def eeprom(path=None):
    data = Path(path or HERE / "synthetic-eeprom.bin").read_bytes()
    if len(data) != 128 or sha(data) != EEPROM_HASH:
        raise ValueError("raw EEPROM backup hash or size mismatch")
    return data
