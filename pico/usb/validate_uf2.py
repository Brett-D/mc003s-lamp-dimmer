import argparse
from pathlib import Path
import struct

MAGIC0 = 0x0A324655
MAGIC1 = 0x9E5D5157
MAGIC_END = 0x0AB16F30
FAMILY = 0xE48BFF56
FLAGS = 0x2000
BASE = 0x10000000


def crc(data):
    value = 0xffffffff
    for b in data:
        value ^= b << 24
        for _ in range(8):
            value = ((value << 1) ^ (0x04c11db7 if value & 0x80000000 else 0)) & 0xffffffff
    return value


def validate(path):
    data = Path(path).read_bytes()
    if not data or len(data) % 512:
        raise ValueError("UF2 size is not a whole number of 512-byte blocks")
    count = len(data) // 512
    payload = {}
    for i in range(count):
        block = data[i * 512:(i + 1) * 512]
        m0, m1, flags, address, size, index, total, family = struct.unpack_from("<8I", block)
        if (m0, m1, struct.unpack_from("<I", block, 508)[0]) != (MAGIC0, MAGIC1, MAGIC_END):
            raise ValueError(f"invalid UF2 magic at block {i}")
        if flags != FLAGS or family != FAMILY:
            raise ValueError(f"RP2040 family flag/ID missing at block {i}: {flags:#x}/{family:#x}")
        if size != 256 or index != i or total != count or address != BASE + i * 256:
            raise ValueError(f"invalid UF2 address/index/size at block {i}")
        if any(block[32 + size:508]):
            raise ValueError(f"nonzero UF2 padding at block {i}")
        payload[address] = block[32:32 + size]
    boot = payload[BASE]
    if boot[:4] == bytes(4) or struct.unpack_from("<I", boot, 252)[0] != crc(boot[:252]):
        raise ValueError("Pico stage-2 boot CRC invalid")
    vector = payload[BASE + 256]
    stack, reset = struct.unpack_from("<II", vector)
    if stack != 0x20042000 or reset & 1 == 0 or not BASE + 256 <= reset < BASE + count * 256:
        raise ValueError("invalid RP2040 vector stack/reset")
    if not (reset & ~1) % 4 == 0:
        raise ValueError("reset vector not 4-byte aligned")
    return count, stack, reset


def validate_timing(path):
    from elftools.elf.elffile import ELFFile
    names = ("get", "set", "line", "data_input", "data_output", "quiet", "output_setup", "delay_us", "bits", "command", "reset_address", "set_address", "enter", "enter_eeprom", "word", "read_id", "config", "config_variant", "rom_setup", "read_info", "read_eeprom", "read_eeprom_words", "adc_raw", "power_mv", "power_on", "load_trim", "advance")
    with Path(path).open("rb") as stream:
        elf = ELFFile(stream)
        data = elf.get_section_by_name(".data")
        if data is None or not data["sh_flags"] & 4 or data["sh_addr"] != 0x20000000:
            raise ValueError("timing functions do not have executable RAM section at 0x20000000")
        symbols = {s.name: s for s in elf.get_section_by_name(".symtab").iter_symbols() if s["st_info"]["type"] == "STT_FUNC"}
        for routine in ("5Phase5start", "8KeyProbe4keys"):
            if not any("6reader" in key and routine in key and s["st_shndx"] == elf.get_section_index(".data")
                       for key, s in symbols.items()):
                raise ValueError(f"reader routine {routine} is not in SRAM")
        for name in names:
            suffix = f"{len(name)}{name}"
            found = [s for key, s in symbols.items() if key.endswith(suffix) and ("9wl2610_id" in key or "21wl2610_usb_programmer" in key) and not key.startswith("__Thumbv6MABSLongThunk")]
            if not found or any(not data["sh_addr"] <= s["st_value"] < data["sh_addr"] + data["sh_size"] for s in found):
                raise ValueError(f"timing function {name} is not resident in executable RAM")
        if not any(s["p_type"] == "PT_LOAD" and s["p_vaddr"] == data["sh_addr"] and s["p_paddr"] >= BASE and s["p_filesz"] >= data["sh_size"] for s in elf.iter_segments()):
            raise ValueError("executable RAM timing section lacks a flash load segment")
    return len(names) + 2, data["sh_size"]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("uf2", type=Path)
    parser.add_argument("--elf", type=Path)
    args = parser.parse_args()
    count, stack, reset = validate(args.uf2)
    print(f"RP2040 flash UF2: {count} blocks; family flag 0x{FLAGS:04X}/0x{FAMILY:08X}; stage-2 CRC valid; stack 0x{stack:08X}; reset 0x{reset:08X}")
    if args.elf:
        names, size = validate_timing(args.elf)
        print(f"RAM timing: {names} GPIO/entry/read functions in executable SRAM; {size} bytes copied from flash")


if __name__ == "__main__":
    main()
