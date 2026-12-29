from pathlib import Path
from struct import pack, unpack_from
from elftools.elf.elffile import ELFFile
import sys


def uf2_blocks(image, base, count):
    blocks = bytearray()
    for i in range(count):
        address = base + i * 256
        blocks += pack("<8I", 0x0a324655, 0x9e5d5157, 0x2000, address, 256, i, count, 0xe48bff56)
        blocks += image[i * 256:(i + 1) * 256] + bytes(220) + pack("<I", 0x0ab16f30)
    assert len(blocks) == count * 512
    assert all(base <= unpack_from("<I", blocks, i * 512 + 12)[0] < base + count * 256 for i in range(count))
    return blocks


def package(elf_path, flash=False):
    base = 0x10000000 if flash else 0x20000000
    image = bytearray(0x200000)
    end = 0
    with Path(elf_path).open("rb") as f:
        elf = ELFFile(f)
        assert elf["e_machine"] == "EM_ARM"
        for section in elf.iter_segments():
            if section["p_type"] != "PT_LOAD" or not section["p_filesz"]:
                continue
            offset = section["p_paddr"] - base
            limit = offset + section["p_filesz"]
            assert 0 <= offset < limit <= len(image)
            image[offset:limit] = section.data()
            end = max(end, limit)
        stack, reset = unpack_from("<II", image, 256)
        assert stack == (0x20042000 if flash else 0x20040000) and reset == elf["e_entry"] and reset & 1
        assert base + 256 <= reset < base + end
        if flash:
            crc = 0xffffffff
            for b in image[:252]:
                crc ^= b << 24
                for _ in range(8):
                    crc = ((crc << 1) ^ (0x04c11db7 if crc & 0x80000000 else 0)) & 0xffffffff
            assert unpack_from("<I", image, 252)[0] == crc
            assert bytes(image[:4]) != bytes(4)

    if not flash:
        image[:20] = pack("<6HII", 0xb672, 0x4802, 0x4685, 0x4802, 0x4700, 0xbf00, stack, reset)
    count = (end + 255) // 256
    return uf2_blocks(image, base, count), base, reset, count


def main():
    flash = "--flash" in sys.argv
    args = [a for a in sys.argv[1:] if a != "--flash"]
    elf_path = Path(args[1]) if len(args) > 1 else Path("target/thumbv6m-none-eabi/release/wl2610-id")
    blocks, base, reset, count = package(elf_path, flash)
    Path(args[0] if args else "wl2610-id-ram.uf2").write_bytes(blocks)
    print(f"{'FLASH' if flash else 'SRAM'} {base:#x}..{base + count * 256 - 1:#x}; reset {reset:#x}; {count} pages")


if __name__ == "__main__":
    main()
