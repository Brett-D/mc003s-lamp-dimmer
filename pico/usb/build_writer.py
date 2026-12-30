import argparse
import hashlib
from pathlib import Path
import subprocess
import sys

from image_validation import STOCK_HASH, eeprom, validate

HERE = Path(__file__).resolve().parent


def main():
    argparse.ArgumentParser(description="Build the persistent USB programmer, without any candidate").parse_args()
    validate(HERE / "synthetic-stock.bin", STOCK_HASH)
    eeprom()
    out = HERE / "unified-pico-usb-v2.1.0.uf2"
    cmd = ["cargo", "+stable-x86_64-pc-windows-msvc", "build", "--locked", "--offline", "--release",
           "--features", "unified", "--target", "thumbv6m-none-eabi"]
    subprocess.run(cmd, cwd=HERE, check=True)
    elf = HERE / "target" / "thumbv6m-none-eabi" / "release" / "wl2610-usb-programmer"
    subprocess.run([sys.executable, str(HERE / "ram_uf2.py"), str(out), str(elf), "--flash"], cwd=HERE, check=True)
    subprocess.run([sys.executable, str(HERE / "validate_uf2.py"), str(out), "--elf", str(elf)], cwd=HERE, check=True)
    print(f"UF2 SHA256 {hashlib.sha256(out.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    main()
