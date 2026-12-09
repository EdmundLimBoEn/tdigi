#!/usr/bin/env python3
"""Exercise a freshly built TDIGI jt9 encoder and decode its audio."""
import os
from pathlib import Path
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

    def test_rejects_lossy_or_invalid_input(self):
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "audio.raw"
            for mode, message, freq, level in [
                (8, "CQ K0EDL OJ11 EXTRA", "1500", "0.5"),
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


if __name__ == "__main__":
    unittest.main()
