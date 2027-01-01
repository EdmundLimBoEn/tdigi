// SPDX-License-Identifier: GPL-3.0-or-later
// Feed little-endian mono PCM16 at 12 kHz on stdin. Compile against fldigi's
// unmodified src/include/jalocha, independently of TDIGI's build and guards.
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include "pj_mfsk.h"

int main(int argc, char **argv) {
    if (argc != 3) return 2;
    MFSK_Receiver<double> rx;
    rx.Default();
    rx.Tones = std::atoi(argv[1]);
    rx.Bandwidth = std::atoi(argv[2]);
    rx.InputSampleRate = 12000;
    rx.SyncThreshold = 6.0;
    rx.FirstCarrierMultiplier =
        (1500.0 - rx.Bandwidth * (1.0 - 0.5 / rx.Tones) / 2.0) / 500.0;
    if (rx.Preset() < 0) return 1;
    unsigned char buf[1024];
    double block[512];
    while (auto n = std::fread(buf, 2, 512, stdin)) {
        for (size_t i = 0; i < n; ++i) {
            int value = buf[i * 2] + 256 * buf[i * 2 + 1];
            if (value > 32767) value -= 65536;
            block[i] = value / 32768.0;
        }
        if (rx.Process(block, n) < 0) return 1;
        unsigned char c;
        while (rx.GetChar(c) > 0) if (c) std::putchar(c);
    }
    return std::ferror(stdin) ? 1 : 0;
}
