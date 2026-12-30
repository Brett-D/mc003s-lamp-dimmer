import hashlib
from pathlib import Path
import struct
import tempfile
import unittest
from unittest import mock
from types import SimpleNamespace

from collect_selected_rom import Collector, DONE, TOKEN, ROLLBACK, main, upload_image
from collect_selected_rom import PRESERVE, PRESERVED, preserve_inputs
from image_validation import CONFIG, INFO, KNOWN_PRIOR_HASH, STOCK_HASH, validate
from validate_uf2 import BASE, FAMILY, FLAGS, MAGIC0, MAGIC1, MAGIC_END, crc, validate as validate_uf2

HERE = Path(__file__).resolve().parent
STOCK = HERE / "synthetic-stock.bin"


def words(line):
    return " ".join(f"{w:04X}" for w in line)


def feed(c, kind, phase, values):
    c.feed(f"FLASH PREF {kind} {phase:04X} {words(values)}")


def hash_feed(c, phase, digest):
    raw = bytes.fromhex(digest)
    for i in range(8):
        feed(c, "HASH", 0x100 + phase * 0x10 + i, struct.unpack(">HH", raw[i * 4:i * 4 + 4]))


def row(c, phase, values):
    feed(c, "INFO", phase, values[:8])
    feed(c, "INFO", phase + 8, values[8:])


def eeprom(c, phase):
    feed(c, "EEPROM", phase, (0, 0xFFFF, 0))


def pulses(c, n):
    for i in range(n):
        c.feed(f"PULSE {i:04X} 0C80 0C81")


class CollectorTests(unittest.TestCase):
    def setUp(self):
        self.stock = struct.unpack("<2048H", STOCK.read_bytes())
        self.selected = list(self.stock)
        for addr in (0x232, 0x3D2, 0x3DD, 0x3E2, 0x605):
            self.selected[addr] = 0x1E4E
        self.selected[0x64E] = 1
        self.selected[0x738] = 1
        self.selected[-1] = 1
        self.selected = tuple(self.selected)
        self.raw = struct.pack("<2048H", *self.selected)
        self.sha = hashlib.sha256(self.raw).hexdigest()
        self.ready = f"READY USBROM/2 v2.1.0 FW {'a'*64} STOCK {STOCK_HASH}"

    def transfer(self, mode, prior, target=None):
        return [self.ready, *(f"ACK {offset:04X}" for offset in range(0,4097,64)),
                f"STAGED {mode} {target or self.sha} {prior} 1234abcd"]

    def dispatch(self, args, lines, chunks=None):
        port = SimpleNamespace(device="MOCK", vid=0x1209, pid=1, serial_number="J2ID01")
        self.port = mock.MagicMock()
        self.port.__enter__.return_value = self.port
        self.port.in_waiting = 8192
        self.port.write.side_effect = len
        if chunks is None:
            stream = "".join(line + "\r\n" for line in lines).encode()
            chunks = (stream[i:i+64] for i in range(0, len(stream), 64))
        self.port.read.side_effect = chunks
        with mock.patch("sys.argv", ["collector", *args]), mock.patch("serial.Serial", return_value=self.port), \
                mock.patch("serial.tools.list_ports.comports", return_value=[port]), mock.patch("builtins.print"):
            main()

    def fixture(self, kind=3, cfg_restore=0, info_restore=False):
        c = Collector(self.selected, self.sha)
        initial = self.sha if kind == 2 else (STOCK_HASH if kind == 3 else KNOWN_PRIOR_HASH if kind == 5 else hashlib.sha256(bytes(4096)).hexdigest())
        for phase in (0x10, 0x11):
            feed(c, "ID", phase, (0x3F1A, 0x3F1A))
            feed(c, "CFG", phase, CONFIG)
            row(c, phase, INFO)
            eeprom(c, phase)
            feed(c, "ROM", phase, (kind, sum(v != 0 for v in self.selected) if kind == 1 else 0 if kind == 2 else 99))
            hash_feed(c, phase, initial)
        if kind in (3, 5):
            feed(c, "CFG", 0x30, (0,) * 8 if cfg_restore else CONFIG)
            row(c, 0x30, (0,) * 16 if info_restore else INFO)
            eeprom(c, 0x30)
            feed(c, "ROM", 0x30, (1, sum(v != 0 for v in self.selected)))
            hash_feed(c, 0x30, hashlib.sha256(bytes(4096)).hexdigest())
            feed(c, "CHECK", 0x30, (1, cfg_restore, 0))
        if info_restore:
            feed(c, "CHECK", 0x40, (2, 0, 0))
            row(c, 0x42, INFO)
        if kind == 2:
            feed(c, "CHECK", 0x50, (2, 0, 0))
        else:
            feed(c, "CHECK", 0x50, (3, cfg_restore, 0))
        feed(c, "ID", 0x60, (0x3F1A, 0x3F1A))
        feed(c, "CFG", 0x60, CONFIG)
        row(c, 0x60, INFO)
        eeprom(c, 0x60)
        feed(c, "ROM", 0x60, (2, 0))
        hash_feed(c, 0x60, self.sha)
        c.feed("FLASH STEP 0005")
        c.feed(DONE)
        return c

    def test_stock_intact_blank_config_info_and_safe_resume(self):
        n = sum(2 for v in self.selected if v) + 2
        for kind, cfg, info, expected in [(3, 0, False, n + 1), (3, 1, True, n + 1 + 8 + 32), (1, 0, False, n), (2, 0, False, 0), (5, 0, False, n + 1)]:
            c = self.fixture(kind, cfg, info)
            pulses(c, expected)
            c.finish()

    def test_mismatches_missing_pulses_and_no_retry(self):
        c = self.fixture()
        with self.assertRaises(ValueError):
            c.finish()
        c = self.fixture(2)
        c.feed("PULSE 0000 0C80 0C81")
        with self.assertRaises(ValueError):
            c.finish()
        c = self.fixture(2)
        with self.assertRaises(ValueError):
            c.feed("STOP - no retry")
        c = self.fixture(2)
        c.events[("EEPROM", 0x11)] = [(1, 0, 0)]
        with self.assertRaises(ValueError):
            c.finish()

    def test_partial_frame_survives_timeout_and_only_read_command_is_sent(self):
        self.dispatch(["--read", "I"], [], [b"ID 3F", b"", b"1A 0001\r", b"\nDONE - read-only\r\n"])
        self.port.write.assert_called_once_with(b"I\n")

    def test_passive_collector_logs_through_done_but_fails_on_a_lost_packet(self):
        self.selected = self.stock
        self.sha = STOCK_HASH
        evidence = self.fixture(5)
        lines = ["FLASH STEP 0005"]
        for (kind, phase), rows in evidence.events.items():
            lines.extend(f"FLASH PREF {kind} {phase:04X} {words(values)}" for values in rows)
        count = 3 + 2 * sum(bool(w) for w in self.stock)
        stream = b"".join(f"PULSE {i:04X} 0C80 0C81 \r\n".encode() for i in range(count))
        damaged = stream[:11] + stream[11+64:]
        lines.extend(damaged.decode().splitlines())
        lines.append(DONE)
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "passive.log"
            with self.assertRaisesRegex(ValueError, r"target readback verified; incomplete pulse telemetry: .*4 missing, 1 malformed"):
                self.dispatch(["--listen", "--source", str(STOCK), "--sha", STOCK_HASH, "--log", str(log)], lines)
            self.port.write.assert_not_called()
            self.port.reset_input_buffer.assert_not_called()
            self.assertEqual(log.read_text().splitlines(), [line.strip() for line in lines])

    def test_bad_pulse_never_hides_stop_or_passes_even_if_all_indices_arrive(self):
        c = self.fixture()
        pulses(c, 3 + 2 * sum(bool(w) for w in self.selected))
        for line in ("PULSE ULSE 0C6A 0CAC 0CA1", "PULSE 0000 0C80 0C80", "PULSE 0001 0000 0C80"):
            c.feed(line)
        with self.assertRaisesRegex(ValueError, "3 malformed/invalid/duplicate"):
            c.finish()
        with self.assertRaisesRegex(ValueError, "STOP - test"):
            c.feed("STOP - test")

    def test_selected_layout_hash_and_14_bit_validation(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "selected.bin"
            p.write_bytes(self.raw)
            self.assertEqual(validate(p, self.sha), self.selected)
            with self.assertRaises(ValueError):
                validate(p, "0" * 64)
            bad = bytearray(self.raw); bad[1] |= 0x80; p.write_bytes(bad)
            with self.assertRaises(ValueError):
                validate(p, hashlib.sha256(bad).hexdigest())
            bad = bytearray(self.raw); bad[8:10] = b"\x00\x00"; p.write_bytes(bad)
            with self.assertRaises(ValueError):
                validate(p, hashlib.sha256(bad).hexdigest())
            bad = bytearray(self.raw); bad[0x605 * 2:0x605 * 2 + 2] = b"\x00\x00"; p.write_bytes(bad)
            with self.assertRaises(ValueError):
                validate(p, hashlib.sha256(bad).hexdigest())

    def test_upload_only_round_trip_and_old_firmware_rejection(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "candidate.bin"
            path.write_bytes(self.raw)
            args = ["--upload", "--source", str(path), "--sha", self.sha]
            for bad in ("READY - selected ROM writer SHA256 " + self.sha, self.ready.replace(STOCK_HASH, "0"*64),
                        self.ready.replace("v2.1.0", "v2.0.0")):
                with self.assertRaisesRegex(ValueError, "incompatible"):
                    self.dispatch(args, [bad])
                self.port.write.assert_not_called()
            self.dispatch(args, self.transfer("CHECK", "0"*64))
            frames = [call.args[0] for call in self.port.write.call_args_list]
            self.assertEqual(len(frames), 66)
            self.assertTrue(frames[0].startswith(b"BEGIN 4096 CHECK "))
            self.assertEqual(frames[-1], b"END\n")
            self.assertEqual(b"".join(bytes.fromhex(frame.split()[2].decode()) for frame in frames[1:-1]), self.raw)
            self.assertFalse(any(frame.startswith(b"ARM-") for frame in frames))

    def test_failed_ack_or_wrong_staging_identity_never_arms(self):
        for at, value in [(1,"ACK 0040"), (4,"ACK 0000"), (10,"STOP - CRC mismatch"),
                          (-1,"STAGED SELECTED-ROM " + "0"*64 + " " + STOCK_HASH + " 1234abcd"),
                          (-1,f"STAGED STOCK-ROLLBACK {self.sha} {STOCK_HASH} 1234abcd")]:
            lines = self.transfer("SELECTED-ROM", STOCK_HASH)
            lines[at] = value
            serial = mock.MagicMock()
            serial.write.side_effect = len
            with self.assertRaises(ValueError):
                upload_image(serial, iter(lines[1:]), self.selected, self.sha, STOCK_HASH, TOKEN)
            self.assertFalse(any(call.args[0].startswith(b"ARM-") for call in serial.write.call_args_list))
        serial = mock.MagicMock()
        serial.write.return_value = 0
        with self.assertRaisesRegex(ValueError, "short USB"):
            upload_image(serial, iter([]), self.selected, self.sha)
        self.assertEqual(serial.write.call_count, 1)

    def test_preserve_rollback_uses_stock_pin_and_never_accepts_another_source(self):
        from collect_selected_rom import PRESERVE_STOCK
        serial = mock.MagicMock()
        serial.write.side_effect = len
        lines = self.transfer(PRESERVE_STOCK[4:], self.sha, STOCK_HASH)
        upload_image(serial, iter(lines[1:]), self.stock, STOCK_HASH, self.sha, PRESERVE_STOCK)
        serial.write.assert_called_with(f"{PRESERVE_STOCK} {STOCK_HASH} {self.sha} 1234abcd\n".encode())
        c = self.fixture(5)
        c.from_sha = self.sha
        with self.assertRaisesRegex(ValueError, "differs from --from-sha"):
            c.finish()

    def test_preserve_requires_two_distinct_matching_captures_and_only_offset_0040(self):
        backup = HERE / "synthetic-eeprom.bin"
        observed = bytearray(backup.read_bytes())
        observed[0x40] = 0
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a.bin", Path(tmp) / "b.bin"
            a.write_bytes(observed)
            b.write_bytes(observed)
            self.assertEqual(preserve_inputs(backup, a, b), hashlib.sha256(observed).hexdigest())
            with self.assertRaisesRegex(ValueError, "separate"):
                preserve_inputs(backup, a, a)
            b.write_bytes(backup.read_bytes())
            with self.assertRaisesRegex(ValueError, "inconsistent"):
                preserve_inputs(backup, a, b)
            for i in (0, 3, 0x40, 127):
                bad = observed.copy()
                bad[i] ^= 1
                a.write_bytes(bad)
                b.write_bytes(bad)
                with self.assertRaisesRegex(ValueError, "0040"):
                    preserve_inputs(backup, a, b)

    def test_preserve_only_arms_on_new_firmware_and_checks_all_four_passes(self):
        backup = HERE / "synthetic-eeprom.bin"
        observed = bytearray(backup.read_bytes())
        observed[0x40] = 0
        digest = hashlib.sha256(observed).hexdigest()
        evidence = self.fixture(5)
        feed(evidence, "CHECK", 1, (0x40, 0xff, 0))
        for phase in (0x10, 0x11, 0x30, 0x60):
            hash_feed(evidence, 0x70 + phase, digest)
        lines = ["FLASH STEP 0005"]
        for (kind, phase), rows in evidence.events.items():
            lines.extend(f"FLASH PREF {kind} {phase:04X} {words(values)}" for values in rows)
        lines.extend(f"PULSE {i:04X} 0C80 0C81" for i in range(3 + 2 * sum(bool(v) for v in self.selected)))
        with tempfile.TemporaryDirectory() as tmp:
            a, b, image = (Path(tmp) / name for name in ("a.bin", "b.bin", "target.bin"))
            a.write_bytes(observed)
            b.write_bytes(observed)
            image.write_bytes(self.raw)
            args = ["--write", "--arm", PRESERVE, "--from-sha", KNOWN_PRIOR_HASH, "--preserve-current-eeprom", "--source", str(image), "--sha", self.sha, "--eeprom", str(backup),
                    "--current-a", str(a), "--current-b", str(b), "--log"]
            with self.assertRaisesRegex(ValueError, "incompatible"):
                self.dispatch([*args, str(Path(tmp) / "old.log")], ["READY - selected ROM writer SHA256 " + self.sha])
            self.port.write.assert_not_called()
            ready = self.transfer(PRESERVE[4:], KNOWN_PRIOR_HASH)
            token = f"{PRESERVE} {self.sha} {KNOWN_PRIOR_HASH} 1234abcd\n".encode()
            self.dispatch([*args, str(Path(tmp) / "ok.log")], [*ready, *lines, PRESERVED])
            self.assertEqual(self.port.write.call_count, 67)
            self.port.write.assert_called_with(token)
            for i, missing in enumerate(("FLASH PREF CHECK 0001", "FLASH PREF HASH 0900", "FLASH PREF HASH 0910",
                                         "FLASH PREF HASH 0B00", "FLASH PREF HASH 0E00", "FLASH PREF EEPROM 0030")):
                with self.assertRaises(ValueError):
                    self.dispatch([*args, str(Path(tmp) / f"bad-{i}.log")],
                                  [*ready, *(line for line in lines if not line.startswith(missing)), PRESERVED])
                self.assertEqual(self.port.write.call_count, 67)
                self.port.write.assert_called_with(token)
            with self.assertRaisesRegex(ValueError, "current EEPROM hash mismatch"):
                self.dispatch([*args, str(Path(tmp) / "changed.log")],
                              [*ready, *("FLASH PREF HASH 0E00 0000 0000" if v.startswith("FLASH PREF HASH 0E00 ") else v for v in lines), PRESERVED])
            with self.assertRaisesRegex(ValueError, "unexpected completion"):
                self.dispatch([*args, str(Path(tmp) / "wrong-mode.log")], [*ready, DONE])
            with mock.patch("sys.stderr"), self.assertRaises(SystemExit):
                self.dispatch(["--command", "ARM-EEPROM-ERASE", *args[1:], str(Path(tmp) / "blocked.log")], ready)
            self.port.write.assert_not_called()
            self.assertEqual(a.read_bytes(), observed)
            self.assertEqual(b.read_bytes(), observed)

    def test_rollback_requires_verified_stock_readback_after_one_arm(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        args = ["--rollback", "--arm", ROLLBACK, "--source", str(STOCK), "--sha", STOCK_HASH, "--from-sha", self.sha, "--log"]
        ready = self.transfer(ROLLBACK[4:], self.sha, STOCK_HASH)
        token = f"{ROLLBACK} {STOCK_HASH} {self.sha} 1234abcd\n".encode()
        for i, completion in enumerate(["DONE - explicit operation complete", DONE, "STOP - mock failure"]):
            with self.assertRaises(ValueError):
                self.dispatch([*args, str(Path(tmp.name)/f"missing-{i}.log")], [*ready, completion])
            self.assertEqual(self.port.write.call_count,67)
            self.port.write.assert_called_with(token)
        self.selected = self.stock
        current = self.sha
        self.sha = STOCK_HASH
        evidence = self.fixture(5)
        for phase in (0x10, 0x11):
            for i in range(8):
                del evidence.events["HASH", 0x100 + phase * 0x10 + i]
            hash_feed(evidence, phase, current)
        lines = [*ready, "FLASH STEP 0005"]
        for (kind, phase), rows in evidence.events.items():
            lines.extend(f"FLASH PREF {kind} {phase:04X} {words(row)}" for row in rows)
        lines.extend(f"PULSE {i:04X} 0C80 0C81" for i in range(3 + 2 * sum(bool(w) for w in self.stock)))
        self.dispatch([*args, str(Path(tmp.name)/"stock.log")], [*lines, DONE])
        self.port.write.assert_called_with(token)
        index = next(i for i, line in enumerate(lines) if line.startswith("FLASH PREF HASH 0700 "))
        lines[index] = "FLASH PREF HASH 0700 0000 0000"
        with self.assertRaisesRegex(ValueError, "final selected ROM hash mismatch"):
            self.dispatch([*args, str(Path(tmp.name)/"bad.log")], [*lines, DONE])

    def test_write_cannot_override_target_or_skip_verification(self):
        args = ["--write", "--source", str(STOCK), "--sha", STOCK_HASH]
        with mock.patch("sys.stderr"), self.assertRaises(SystemExit):
            self.dispatch([*args, "--selected-sha", self.sha], [self.ready])
        self.port.write.assert_not_called()
        with mock.patch("sys.stderr"), self.assertRaises(SystemExit):
            self.dispatch(args, [self.ready])
        self.port.write.assert_not_called()
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "selected.bin"
            path.write_bytes(self.raw)
            for mode in (["--write"], ["--command", TOKEN], ["--upload", "--arm", TOKEN], ["--write","--arm",ROLLBACK]):
                with mock.patch("sys.stderr"), self.assertRaises(SystemExit):
                    self.dispatch([*mode, "--source", str(path), "--sha", self.sha, "--from-sha", STOCK_HASH,
                                   "--log",str(Path(tmp)/"rejected.log")], [self.ready, DONE])
                self.port.write.assert_not_called()

    def test_invalid_or_missing_receiver_id_is_not_success(self):
        for lines in (["ID 3FFF 0000"], ["ID 3F1A 0000"], ["ID 3FFF 0001"], []):
            with self.assertRaisesRegex(ValueError, "receiver ID"):
                self.dispatch(["--read", "I"], [*lines, "DONE - read-only"])
        self.dispatch(["--read", "I"], ["ID 3F1A 0001", "DONE - read-only"])
        self.port.write.assert_called_once_with(b"I\n")

    def test_read_only_entry_stop_is_logged_without_retry_or_stale_backup(self):
        lines = ["Q RAIL 0000 0017 0C91 0018", "READ ENTRY 0000 0188 0000 0000 4B80 0C91",
                 "READ ID 3FFF", "STOP - all-high ID; no receiver response"]
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "failed.log"
            output = Path(tmp) / "read.bin"
            with self.assertRaisesRegex(ValueError, "all-high ID"):
                self.dispatch(["--read", "Q", "--log", str(log), "--eeprom-out", str(output)], lines)
            self.port.write.assert_called_once_with(b"Q\n")
            self.assertEqual(log.read_text().splitlines(), lines)
            self.assertFalse(output.exists())

    def test_id_key_probe_logs_failure_without_retry_and_accepts_complete_pass(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "probe.log"
            lines = ["READ ENTRY 0000 0057 0000 0000 0083 0CA0", "READ KEY 0002 0004 0005 0001",
                     "STOP - key GPIO readback mismatch"]
            with self.assertRaisesRegex(ValueError, "GPIO readback mismatch"):
                self.dispatch(["--read", "I", "--log", str(path)], lines)
            self.assertEqual(path.read_text().splitlines(), lines)
            self.port.write.assert_called_once_with(b"I\n")
        for sample in ("0002 0004 0005 0001", "0F3C 0000 0000 0000"):
            with self.assertRaisesRegex(ValueError, "GPIO check"):
                self.dispatch(["--read", "I"], ["READ KEY " + sample, "ID 3F1A 0001", "DONE - read-only"])
        self.dispatch(["--read", "I"], ["READ KEY 0F3D 0000 0000 0000", "ID 3F1A 0001", "DONE - read-only"])
        self.port.write.assert_called_once_with(b"I\n")

    def test_quick_read_requires_both_config_rows_and_full_info_even_when_valid_flags_pass(self):
        lines = ["Q ID 3F1A 0001", "Q CFG RAW " + words(CONFIG), "Q CFG TRIM " + words(CONFIG),
                 "Q INFO 0068 " + words(INFO[:8]), "Q INFO 0070 " + words(INFO[8:]),
                 "Q VALID 0001 0001 0001 0001", "Q BACKUP 0000"]
        lines.extend(f"Q EEPROM {i:04X} " + words(range(i, i + 16)) for i in range(0, 128, 16))
        lines.append("DONE - quick read-only checks; Q may be repeated")
        self.dispatch(["--read", "Q"], lines)
        for missing in (1, 2, 3, 4):
            with self.assertRaisesRegex(ValueError, "config|info"):
                self.dispatch(["--read", "Q"], lines[:missing] + lines[missing+1:])
            self.port.write.assert_called_once_with(b"Q\n")

    def test_rom_hash_rows_are_separate_from_data_and_required_before_saving(self):
        def rows(data):
            for i in range(0, 2048, 32):
                yield f"ROM {i:04X} {words(data[i:i+32])}"
            digest = hashlib.sha256(struct.pack("<2048H", *data)).digest()
            for i in reversed(range(8)):
                yield f"ROM HASH {i:04X} {words(struct.unpack_from('>HH', digest, i*4))}"
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "read.bin"
            data = list(rows(self.selected))
            for bad in (data[:-1], data[1:], data + data[-1:], data[:-1] + ["ROM HASH 0000 0000 0000"],
                        list(rows([0x3fff] * 2048))):
                with self.assertRaisesRegex(ValueError, "incomplete|duplicate|mismatch|all-high"):
                    self.dispatch(["--read", "R", "--rom-out", str(path)], [*bad, "DONE - ROM 2048 words"])
                self.assertFalse(path.exists())
            for mode in ("R", "G"):
                with self.assertRaisesRegex(ValueError, "requested SHA-256"):
                    self.dispatch(["--read", mode, "--rom-out", str(path), "--sha", STOCK_HASH], [*data, "DONE - ROM 2048 words"])
                self.assertFalse(path.exists())
                self.dispatch(["--read", mode, "--rom-out", str(path), "--sha", self.sha], [*data, "DONE - ROM 2048 words"])
                self.assertEqual(path.read_bytes(), self.raw)
                self.port.write.assert_called_once_with(mode.encode() + b"\n")
                path.unlink()

    def test_stock_rollback_is_explicit_and_known_prior_is_hash_pinned(self):
        self.assertEqual(validate(STOCK, STOCK_HASH), self.stock)
        c = self.fixture(5)
        c.events[("HASH", 0x200)] = [(0, 0)]
        with self.assertRaises(ValueError):
            c.finish()
        c = Collector(self.selected, self.sha, "a" * 64)
        self.assertEqual(c.from_sha, "a" * 64)

    def test_staged_indication_layout_is_not_mandatory(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "staged.bin"
            selected = list(self.stock)
            for addr in (0x232, 0x3D2, 0x3DD, 0x3E2):
                selected[addr] = 0x1E4E
            selected[0x232] = 0x1F3B
            selected[0x4EC] = 0x1FFC
            selected[0x64E] = 1
            selected[0x749] = 1
            selected[0x73B] = 1
            selected[0x7FC:] = [1, 1, 1, 1]
            raw = struct.pack("<2048H", *selected); p.write_bytes(raw)
            self.assertEqual(validate(p, hashlib.sha256(raw).hexdigest()), tuple(selected))
            for addr, value in [(0x4EC, 0x1FFD), (0x605, 0x1E4E), (0x232, 0x1F49)]:
                bad = selected.copy(); bad[addr] = value; raw = struct.pack("<2048H", *bad); p.write_bytes(raw)
                if addr == 0x4EC:
                    bad[0x7FD] = 1
                    raw = struct.pack("<2048H", *bad); p.write_bytes(raw)
                if addr == 0x232:
                    bad[0x749] = 1
                    raw = struct.pack("<2048H", *bad); p.write_bytes(raw)
                self.assertEqual(validate(p, hashlib.sha256(raw).hexdigest()), tuple(bad))

    def test_flash_uf2_requires_rp2040_family_flag(self):
        def block(index, flags):
            data = bytearray(256)
            if index == 0:
                data[0] = 1
                struct.pack_into("<I", data, 252, crc(data[:252]))
            elif index == 1:
                struct.pack_into("<II", data, 0, 0x20042000, 0x100001C1)
            return struct.pack("<8I", MAGIC0, MAGIC1, flags, BASE + index * 256, 256, index, 2, FAMILY) + data + bytes(220) + struct.pack("<I", MAGIC_END)
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "flash.uf2"
            p.write_bytes(block(0, FLAGS) + block(1, FLAGS))
            self.assertEqual(validate_uf2(p), (2, 0x20042000, 0x100001C1))
            p.write_bytes(block(0, 0) + block(1, 0))
            with self.assertRaisesRegex(ValueError, "family flag"):
                validate_uf2(p)


if __name__ == "__main__":
    unittest.main()
