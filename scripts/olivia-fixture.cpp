// SPDX-License-Identifier: GPL-3.0-or-later
// Test generator. File/stdout only, 8 kHz f32. No audio device.
#include <cstdio>
#include <cstdlib>
#include <cmath>
#include <vector>
#include "pj_mfsk.h"
int main(int argc, char **argv) {
    if (argc != 3) return 2;
    MFSK_Transmitter<float> encoder;
    encoder.Default();
    encoder.Tones = std::atoi(argv[1]);
    if (encoder.Tones != 8 && encoder.Tones != 16) return 2;
    encoder.Bandwidth = 500;
    encoder.FirstCarrierMultiplier = (1500 - 250 * (1.0 - 0.5/encoder.Tones)) / 500;
    if (encoder.Preset() < 0) return 1;
    encoder.Start();
    for (int i = 0; i < 24; ++i) encoder.PutChar(0);
    for (const char *c = argv[2]; *c; ++c) encoder.PutChar(*c);
    for (int i = 0; i < 24; ++i) encoder.PutChar(0);
    encoder.Stop();
    std::vector<double> block(encoder.MaxOutputLen);
    while (encoder.Running()) {
        int n = encoder.Output(block.data());
        if (n < 0) return 1;
        for (int j = 0; j < n; ++j) {
            float sample = std::isfinite(block[j]) ? block[j] : 0;
            if (std::fwrite(&sample, sizeof(sample), 1, stdout) != 1) return 1;
        }
    }
}
