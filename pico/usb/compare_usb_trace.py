"""Offline only: Python frame producer -> Rust decoder -> independent pin trace audit."""
import argparse
import filecmp
import io
from pathlib import Path
import subprocess
import sys

from collect_selected_rom import PRESERVE, PRESERVE_STOCK, upload_image
from image_validation import STOCK_HASH, hash_pin, validate

HERE = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--sha", required=True, type=hash_pin)
    parser.add_argument("--from-sha", required=True, type=hash_pin)
    parser.add_argument("--baseline", required=True, type=Path)
    parser.add_argument("--trace", required=True, type=Path)
    args = parser.parse_args()
    if args.trace.resolve() == args.baseline.resolve() or args.trace.exists():
        parser.error("use a fresh trace path; never overwrite the reference")
    words = validate(args.source, args.sha)
    token = PRESERVE_STOCK if args.sha == STOCK_HASH else PRESERVE
    acknowledgements = [f"ACK {offset:04X}" for offset in range(0,4097,64)]
    acknowledgements.append(f"STAGED {token[4:]} {args.sha} {args.from_sha} 1234abcd")
    frames = io.BytesIO()
    upload_image(frames, iter(acknowledgements), words, args.sha, args.from_sha, token)
    subprocess.run([str(HERE / "host.exe"), "--usb-frames", str(args.source), args.sha, str(args.trace)],
                   input=frames.getvalue(), check=True)
    if not filecmp.cmp(args.trace, args.baseline, shallow=False):
        raise ValueError("simulated trace differs from the pinned baseline")
    subprocess.run([sys.executable, "-B", str(HERE / "validate_trace.py"), "--trace", str(args.trace),
                    "--source", str(args.source), "--sha", args.sha], check=True)
    print("USB reassembly and all simulated edges match the pinned baseline byte for byte")


if __name__ == "__main__":
    main()
