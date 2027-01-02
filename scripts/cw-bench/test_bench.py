import unittest

import numpy as np
from run import RATE, TEXT, key, score, synth, transcript


class BenchmarkTests(unittest.TestCase):
    def test_dits_and_gaps(self):
        # E, E, word break, T = 1+3+1+7+3 units at 60 ms.
        x = key("EE T", 20, "awgn", None)
        self.assertEqual(len(x), int((2.5 + 15 * 0.06) * RATE))
        self.assertEqual(np.count_nonzero(x > 0.5), 5 * 720 - 3 * 60)

    def test_snr(self):
        # Independently measure the residual in 2500 Hz of positive FFT bins.
        for db in (-10, 0, 20):
            x = synth("awgn", 1, 20, db, TEXT[1])
            t = np.arange(len(x)) / RATE
            clean = 0.04 * np.sin(2 * np.pi * 700 * t) * key(TEXT[1], 20, "awgn", None)
            bins = np.fft.rfftfreq(len(x), 1 / RATE)
            power = abs(np.fft.rfft(x - clean) / len(x)) ** 2
            noise = 2 * power[(bins >= 300) & (bins < 2800)].sum()
            measured = 10 * np.log10((0.04**2 / 2) / noise)
            self.assertAlmostEqual(measured, db, delta=0.1)

    def test_alignment(self):
        got, first = transcript(
            "CQ +", [(120, " T "), (2400, "C"), (3600, "Q  "), (4800, "<AR>")]
        )
        self.assertEqual((got, first), ("T CQ +", 200))
        self.assertEqual(transcript("CQ", []), ("", ""))
        self.assertEqual(score("CQ +", "CQ AR")["edits"], 0)
        self.assertEqual(score("CQ +", "")["cer"], 1)
        self.assertEqual(score("Q", "Q Q Q")["word_accuracy"], -1)
        self.assertEqual(score("AR1", "AR1")["edits"], 0)


if __name__ == "__main__":
    unittest.main()
