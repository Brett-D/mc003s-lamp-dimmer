import argparse
import csv
from pathlib import Path

from image_validation import CONFIG, validate


def read(path):
    phases = {}
    with Path(path).open() as f:
        for row in csv.DictReader(f):
            phases.setdefault(row["phase"], []).append(row)
    return phases


def decode(rows):
    model = False
    sda = False
    clock = False
    frame = []
    data = []
    commands = []
    for row in rows:
        pin, level = row["pin"], int(row["level"])
        if pin == "MODEL" and bool(level) != model:
            model = bool(level)
            if model:
                frame = []
                data = []
            elif len(frame) == 8:
                value = sum(bit << (7 - i) for i, bit in enumerate(frame))
                commands.append((value, data))
            frame = []
        elif pin == "SDA":
            sda = bool(level)
        elif pin == "SCK" and bool(level) != clock:
            clock = bool(level)
            if clock:
                if model:
                    frame.append(int(sda))
                elif commands:
                    data.append(int(sda))
    return commands


def val(bits):
    return sum(b << (len(bits) - i - 1) for i, b in enumerate(bits))


def command_values(rows):
    output = []
    for value, bits in decode(rows):
        if value in (0x05, 0x0B):
            if value == 0x05 and not bits:
                output.append((value, None))
            else:
                output.append((value, val(bits)))
        else:
            output.append((value, None))
    return output


def pulses(rows, name):
    return sum(row["event"] == name for row in rows)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--trace", type=Path, required=True)
    p.add_argument("--source", type=Path, required=True)
    p.add_argument("--sha", required=True)
    p.add_argument("--baseline", type=Path)
    a = p.parse_args()
    selected = validate(a.source, a.sha)
    phases = read(a.trace)
    if a.baseline:
        baseline = read(a.baseline)
        for phase in ("ERASE", "CONFIG-RESTORE-COMBINED", "ROM-ONLY-CURSOR", "INFO-RESTORE-1", "INFO-RESTORE-2"):
            assert phases[phase] == baseline[phase], f"{phase} differs from proven baseline"
        print("All erase/program command, timing and pulse events match proven baseline")
    erase = command_values(phases["ERASE"])
    assert erase[-24:] == [(0x05, 0x3FFF), (0x01, None), (0x0B, 0)] + [(0x06, None), (0, None)] * 8 + [(0x0B, 0), (0x0C, None), (0x0E, None), (0x0F, None), (0, None)]
    assert pulses(phases["ERASE"], "ERASE_PULSE") == 1
    cursor = [(0x05, 0x3FFF), (0x01, None)] + [(0x06, None), (0, None)] * 8 + [(0x0B, 0)]
    rom = command_values(phases["ROM-ONLY-CURSOR"])
    assert rom[:2] == [(0x0F, None), (0x0B, 0)]
    assert rom[2:2 + len(cursor)] == cursor
    assert (0x0D, None) not in rom and (0x0C, None) not in rom and (0x0E, None) not in rom
    assert rom[-4:] == [(0x0B, 0x7FF), (0x05, None), (0x05, selected[-1]), (0x05, selected[-1])]
    assert pulses(phases["ROM-ONLY-CURSOR"], "ROM_PULSE") == sum(2 for v in selected if v) + 2
    combined = command_values(phases["CONFIG-RESTORE-COMBINED"])
    assert combined[:4] == [(0x0F, None), (0x0B, 0), (0x05, 0x3FFF), (0x01, None)]
    assert combined[4:28] == [entry for w in CONFIG for entry in ((0x05, w), (0x06, None), (0, None))]
    assert pulses(phases["CONFIG-RESTORE-COMBINED"], "CONFIG_ROM_PULSE") == 8 + sum(2 for v in selected if v) + 2
    payload = []
    for word in selected:
        payload.extend([(5, word), (5, word)] if word else [(5, None)])
        payload.extend([(6, None), (0, None)])
    payload.extend([(11, 0x7ff), (5, None), (5, selected[-1]), (5, selected[-1])])
    if rom[2 + len(cursor):] != payload or combined[28:] != payload:
        raise ValueError("decoded program words, advances or final-address handling differ from selected image")
    for phase in ("INFO-RESTORE-1", "INFO-RESTORE-2"):
        assert pulses(phases[phase], "INFO_PULSE") == 16
    print("ERASE: 1 pulse; vendor suffix exact; ROM-only cursor: trim + 8 skips + address 0; last address 07FF explicit")
    print(f"ROM: {sum(2 for v in selected if v) + 2} pulses; combined config+ROM: {8 + sum(2 for v in selected if v) + 2}; info: 16+16")


if __name__ == "__main__":
    main()
