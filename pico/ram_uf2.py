import argparse
import struct
from pathlib import Path


def image(elf):
    if elf[:7] != b"\x7fELF\x01\x01\x01" or struct.unpack_from("<H", elf, 18)[0] != 40:
        raise ValueError("expected a little-endian ARM ELF32")
    entry = struct.unpack_from("<I", elf, 24)[0]
    phoff = struct.unpack_from("<I", elf, 28)[0]
    phsize, phnum = struct.unpack_from("<HH", elf, 42)
    image = bytearray(0x20000)
    end = 0
    for index in range(phnum):
        ptype, offset, vaddr, paddr, filesz, memsz, _, _ = struct.unpack_from("<8I", elf, phoff + index * phsize)
        if ptype != 1 or not filesz:
            continue
        if filesz > memsz or not 0x20000000 <= paddr <= 0x2001ffff:
            raise ValueError("invalid SRAM segment")
        start = paddr - 0x20000000
        if start < 256 or start + filesz > len(image):
            raise ValueError("segment outside SRAM UF2 region")
        image[start:start + filesz] = elf[offset:offset + filesz]
        end = max(end, start + filesz)
    stack, reset = struct.unpack_from("<II", image, 256)
    if stack != 0x20040000 or reset != entry or not reset & 1 or not 0x20000100 <= reset < 0x20000000 + end:
        raise ValueError("invalid Cortex-M vector/reset")
    image[:20] = struct.pack("<6HII", 0xb672, 0x4802, 0x4685, 0x4802, 0x4700, 0xbf00, stack, reset)
    count = (end + 255) // 256
    output = bytearray()
    for i in range(count):
        address = 0x20000000 + i * 256
        output += struct.pack("<8I", 0x0a324655, 0x9e5d5157, 0x2000, address, 256, i, count, 0xe48bff56)
        output += image[i * 256:(i + 1) * 256] + bytes(220) + struct.pack("<I", 0x0ab16f30)
    return bytes(output)


def main():
    p = argparse.ArgumentParser(description="Package an RP2040 SRAM ELF as a UF2 (does not flash Pico)")
    p.add_argument("elf", type=Path)
    p.add_argument("uf2", type=Path)
    args = p.parse_args()
    data = image(args.elf.read_bytes())
    args.uf2.write_bytes(data)
    print(f"{len(data) // 512} SRAM UF2 pages")


if __name__ == "__main__":
    main()
