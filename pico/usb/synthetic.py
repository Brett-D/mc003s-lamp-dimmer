"""Create non-device test inputs locally. Refuse to overwrite differing files."""
from pathlib import Path
import hashlib
import struct

HERE = Path(__file__).resolve().parent


def fixtures():
    stock = [0] * 2048
    for index, word in {
        0: 0x180a, 4: 0x00fe, 9: 0x1a96, 10: 0x1d92, 0x194: 0x3264,
        0x1ba: 0x01c0, 0x232: 0x2a83, 0x3d2: 0x01bc, 0x3dd: 0x217a,
        0x3e2: 0x133f, 0x605: 0x290b, 0x4ec: 0x03f4,
    }.items():
        stock[index] = word
    prior = stock.copy()
    for address in (0x232, 0x3d2, 0x3dd, 0x3e2, 0x605):
        prior[address] = 0x1e4e
    prior[0x64e] = prior[0x738] = 1
    target = prior.copy()
    target[0x64e] = 2
    blank = bytes([255]) * 128
    current = blank[:64] + bytes(1) + blank[65:]
    return {
        "synthetic-stock.bin": struct.pack("<2048H", *stock),
        "synthetic-prior.bin": struct.pack("<2048H", *prior),
        "synthetic-target.bin": struct.pack("<2048H", *target),
        "synthetic-eeprom.bin": blank,
        "synthetic-a.bin": current,
        "synthetic-b.bin": current,
    }


if __name__ == "__main__":
    for name, data in fixtures().items():
        path = HERE / name
        if path.exists():
            if path.read_bytes() != data:
                raise ValueError(f"{name} differs; refusing to overwrite it")
        else:
            with path.open("xb") as output:
                output.write(data)
        print(name, hashlib.sha256(data).hexdigest())
