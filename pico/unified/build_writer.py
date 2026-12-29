import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import sys

from image_validation import eeprom, hash_pin, validate

HERE = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser(description="Build a private selected ROM UF2 offline")
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--sha", required=True)
    parser.add_argument("--from-sha", help="additional explicitly trusted current ROM hash")
    parser.add_argument("--backup", type=Path, help="external backup directory; required for target writes")
    parser.add_argument("--out", type=Path, default=HERE / "unified-pico-v1.uf2")
    args = parser.parse_args()
    selected = validate(args.source, args.sha)
    if args.backup:
        eeprom(args.backup / "eeprom.bin")
        validate(args.backup / "rom.bin", hashlib.sha256((args.backup / "rom.bin").read_bytes()).hexdigest())
    out = args.out.resolve()
    from_hash = hash_pin(args.from_sha) if args.from_sha else None
    env = dict(os.environ, SELECTED_SOURCE=str(args.source.resolve()), SELECTED_SHA=args.sha.lower())
    if args.backup: env["BACKUP_DIR"] = str(args.backup.resolve())
    else: env.pop("BACKUP_DIR", None)
    if from_hash:
        env["SELECTED_FROM_SHA"] = from_hash
    else:
        env.pop("SELECTED_FROM_SHA", None)
    cmd = ["cargo", "+stable-x86_64-pc-windows-msvc", "build", "--offline", "--release",
           "--features", "unified", "--target", "thumbv6m-none-eabi"]
    subprocess.run(cmd, cwd=HERE, env=env, check=True)
    elf = HERE / "target" / "thumbv6m-none-eabi" / "release" / "wl2610-id"
    subprocess.run([sys.executable, str(HERE / "ram_uf2.py"), str(out), str(elf)], cwd=HERE, check=True)
    print(f"SELECTED SHA256 {args.sha.lower()}")
    print(f"UF2 SHA256 {hashlib.sha256(out.read_bytes()).hexdigest()}")
    print(f"ROM PROGRAM PULSES {sum(2 for v in selected if v) + 2}")


if __name__ == "__main__":
    main()
