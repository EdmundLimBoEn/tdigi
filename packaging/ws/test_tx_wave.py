#!/usr/bin/env python3
"""Exercise a freshly built TDIGI jt9 encoder and decode its audio."""
import os
from pathlib import Path
import random
import struct
import subprocess
import tempfile
import unittest
import wave


JT9 = Path(os.environ["TDIGI_JT9_EXE"]).resolve()


class TxWaveTest(unittest.TestCase):
    def test_waveforms_decode(self):
        for mode, decoder_flag, frames in [(8, "-8", 151680), (4, "-5", 60480)]:
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                raw = root / "audio.raw"
                message = "CQ K0EDL OJ11"
                subprocess.run(
                    [JT9, "--tdigi-tx-wave", str(mode), message, "1500", "0.5", raw],
                    check=True, timeout=30,
                )
                data = raw.read_bytes()
                self.assertEqual(len(data), frames * 2)
                samples = struct.unpack(f"<{frames}h", data)
                self.assertGreater(max(samples), 15000)
                self.assertLessEqual(max(abs(value) for value in samples), 16384)
                wav = root / "261205_000000.wav"
                slot_frames = 180000 if mode == 8 else 90000
                with wave.open(str(wav), "wb") as output:
                    output.setparams((1, 2, 12000, slot_frames, "NONE", "not compressed"))
                    output.writeframes(b"\0" * 12000 + data + b"\0" * (2 * (slot_frames - 6000 - frames)))
                decoded = subprocess.run(
                    [JT9, decoder_flag, "-p", "15" if mode == 8 else "7", "-d", "3",
                     "-a", root, "-t", root, wav],
                    text=True, capture_output=True, check=True, timeout=30,
                )
                self.assertIn(message, decoded.stdout)

    def test_noise_and_drift(self):
        rng = random.Random(7760)
        decoders = [JT9]
        if reference := os.environ.get("TDIGI_REFERENCE_JT9"):
            decoders.append(Path(reference).resolve())
        for mode, flag, slot in [(8, "-8", 180000), (4, "-5", 90000)]:
            for message in ["K1ABC K0EDL -12", "CQ DX K1ABC/P FN42"]:
                with self.subTest(mode=mode, message=message), tempfile.TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    raw = root / "audio.raw"
                    freq = rng.randint(600, 2300)
                    subprocess.run(
                        [JT9, "--tdigi-tx-wave", str(mode), message, str(freq), "0.25", raw],
                        check=True, timeout=30,
                    )
                    data = raw.read_bytes()
                    samples = struct.unpack(f"<{len(data) // 2}h", data)
                    pcm = [round(rng.gauss(0, 1800)) for _ in range(slot)]
                    start = 6000 + rng.randint(-1000, 1000)
                    # Quadratic time warp gives a linear frequency drift in Hz.
                    drift = rng.uniform(-1.6, 1.6)
                    for i in range(len(samples)):
                        pos = i + drift * i * i / (2 * freq * len(samples))
                        j = int(pos)
                        if j + 1 >= len(samples):
                            break
                        pcm[start + i] += round(samples[j] + (pos - j) * (samples[j + 1] - samples[j]))
                    wav = root / "261205_000000.wav"
                    with wave.open(str(wav), "wb") as output:
                        output.setparams((1, 2, 12000, slot, "NONE", "not compressed"))
                        output.writeframes(struct.pack(f"<{slot}h", *pcm))
                    for decoder in decoders:
                        decoded = subprocess.run(
                            [decoder, flag, "-p", "15" if mode == 8 else "7", "-w", "0",
                             "-d", "2", "-a", root, "-t", root, wav],
                            cwd=root, text=True, capture_output=True, check=True, timeout=30,
                        )
                        rows = [line.split() for line in decoded.stdout.splitlines() if message in line]
                        self.assertTrue(any(" ".join(row[5:]) == message and abs(int(row[3]) - freq) <= 4
                                            for row in rows), (decoder, decoded.stdout))

    def test_unwhitened_contest_payload(self):
        # WSJT-X ft8code "<PA9XYZ> <G4ABC> 580256 KP40HU"
        bits = "10000111101100101010110110010100110110001000000000101010111011110110111100101"
        for mode in (8, 4):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                raw = root / "audio.raw"
                subprocess.run(
                    [JT9, "--tdigi-tx-wave", str(mode), "<PA9XYZ> <G4ABC> 580256 KP40HU",
                     "1500", "0.5", raw], check=True, timeout=30,
                )
                wav = root / "261205_000000.wav"
                slot = 180000 if mode == 8 else 90000
                with wave.open(str(wav), "wb") as output:
                    output.setparams((1, 2, 12000, slot, "NONE", "not compressed"))
                    output.writeframes((bytes(12000) + raw.read_bytes()).ljust(2 * slot, b"\0"))
                decoded = subprocess.run(
                    [JT9, "-8" if mode == 8 else "-5", "-d", "2", "-w", "0", wav],
                    cwd=root, env=dict(os.environ, TDIGI_PAYLOAD77="1"),
                    text=True, capture_output=True, check=True, timeout=30,
                )
                row, = [line for line in decoded.stdout.splitlines() if "KP40HU" in line]
                self.assertEqual(row[24:61].strip(), "<...> <...> 580256 KP40HU")
                self.assertEqual(row[64:], " " + bits)

    def test_rejects_lossy_or_invalid_input(self):
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "audio.raw"
            for mode, message, freq, level in [
                (8, "CQ K0EDL OJ11 EXTRA", "1500", "0.5"),
                (8, "CQ 3DA0ABC KG53", "1500", "0.5"),
                (4, "W1AW K1ABC/P", "1500", "0.5"),
                (8, "W1AW K1ABC R-00", "1500", "0.5"),
                (4, "CQ K0EDL OJ11", "NaN", "0.5"),
                (8, "CQ K0EDL OJ11", "1500", "NaN"),
                (4, "CQ K0EDL OJ11", "1500", "1.1"),
            ]:
                with self.subTest(mode=mode, message=message, freq=freq, level=level):
                    result = subprocess.run(
                        [JT9, "--tdigi-tx-wave", str(mode), message, freq, level, output],
                        capture_output=True, timeout=30,
                    )
                    self.assertNotEqual(result.returncode, 0)
                    self.assertFalse(output.exists())

    def test_encoder_handles_random_message_inputs(self):
        rng = random.Random(7760)
        alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 /+-?.<>\t"
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "audio.raw"
            for _ in range(128):
                message = "".join(rng.choice(alphabet) for _ in range(rng.randrange(71)))
                mode = rng.choice((8, 4))
                output.unlink(missing_ok=True)
                result = subprocess.run(
                    [JT9, "--tdigi-tx-wave", str(mode), message, "1500", "0.5", output],
                    capture_output=True, timeout=10,
                )
                self.assertIn(result.returncode, (0, 1), (message, result.stderr))
                self.assertNotIn(b"Fortran runtime error", result.stderr)
                if result.returncode == 0:
                    self.assertEqual(output.stat().st_size, 2 * (151680 if mode == 8 else 60480))
                else:
                    self.assertFalse(output.exists())


if __name__ == "__main__":
    unittest.main()
