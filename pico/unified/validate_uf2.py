import argparse
from pathlib import Path
import struct

MAGIC0 = 0x0A324655
MAGIC1 = 0x9E5D5157
MAGIC_END = 0x0AB16F30
FAMILY = 0xE48BFF56
FLAGS = 0x2000
BASE = 0x10000000
SRAM_BASE = 0x20000000


def crc(data):
    value = 0xffffffff
    for b in data:
        value ^= b << 24
        for _ in range(8):
            value = ((value << 1) ^ (0x04c11db7 if value & 0x80000000 else 0)) & 0xffffffff
    return value


def validate(path, sram=False):
    data = Path(path).read_bytes()
    if not data or len(data) % 512:
        raise ValueError("UF2 size is not a whole number of 512-byte blocks")
    count = len(data) // 512
    base = SRAM_BASE if sram else BASE
    payload = {}
    for i in range(count):
        block = data[i * 512:(i + 1) * 512]
        m0, m1, flags, address, size, index, total, family = struct.unpack_from("<8I", block)
        if (m0, m1, struct.unpack_from("<I", block, 508)[0]) != (MAGIC0, MAGIC1, MAGIC_END):
            raise ValueError(f"invalid UF2 magic at block {i}")
        if flags != FLAGS or family != FAMILY:
            raise ValueError(f"RP2040 family flag/ID missing at block {i}: {flags:#x}/{family:#x}")
        if size != 256 or index != i or total != count or address != base + i * 256:
            raise ValueError(f"invalid UF2 address/index/size at block {i}")
        if any(block[32 + size:508]):
            raise ValueError(f"nonzero UF2 padding at block {i}")
        payload[address] = block[32:32 + size]
    if count < 2:
        raise ValueError("UF2 is missing vector block")
    if sram:
        if struct.unpack_from("<6H", payload[base]) != (0xb672, 0x4802, 0x4685, 0x4802, 0x4700, 0xbf00):
            raise ValueError("Pico SRAM boot stub invalid")
        stack, reset = struct.unpack_from("<II", payload[base], 12)
    else:
        boot = payload[base]
        if boot[:4] == bytes(4) or struct.unpack_from("<I", boot, 252)[0] != crc(boot[:252]):
            raise ValueError("Pico stage-2 boot CRC invalid")
        stack, reset = struct.unpack_from("<II", payload[base + 256])
    if stack != (0x20040000 if sram else 0x20042000) or reset & 1 == 0 or not base + 256 <= reset < base + count * 256:
        raise ValueError("invalid RP2040 vector stack/reset")
    vector = struct.unpack_from("<II", payload[base + 256])
    if sram and vector != (stack, reset):
        raise ValueError("Pico SRAM stub and vector disagree")
    if (reset & ~1) % 4:
        raise ValueError("reset vector not 4-byte aligned")
    return count, stack, reset


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("uf2", type=Path)
    parser.add_argument("--sram", action="store_true", help="validate public SRAM UF2 instead of Pico-flash UF2")
    args = parser.parse_args()
    count, stack, reset = validate(args.uf2, args.sram)
    print(f"RP2040 {'SRAM' if args.sram else 'flash'} UF2: {count} blocks; family flag 0x{FLAGS:04X}/0x{FAMILY:08X}; stack 0x{stack:08X}; reset 0x{reset:08X}")


if __name__ == "__main__":
    main()
