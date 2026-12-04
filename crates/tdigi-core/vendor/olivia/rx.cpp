// SPDX-License-Identifier: GPL-3.0-or-later
// RX-only adapter for fldigi's MFSK receiver.
#include <cmath>
#include <memory>
#include "pj_mfsk.h"

namespace {
double band_power(const float *block, int n, int center, double *peak = nullptr) {
    double sum = 0;
    for (int freq = center - 250; freq <= center + 250; freq += 25) {
        const double coeff = 2 * std::cos(2 * std::acos(-1.0) * freq / 12000);
        double prev = 0, old = 0;
        for (int i = 0; i < n; ++i) {
            double next = block[i] + coeff * prev - old;
            old = prev;
            prev = next;
        }
        const double power = old*old + prev*prev - coeff*prev*old;
        sum += power;
        if (peak && power > *peak) *peak = power;
    }
    return sum;
}

struct Rx {
    MFSK_Receiver<float> modem;
    double pass = 0, reference = 0, tone_fraction = 0;
};
}

extern "C" {
void *tdigi_olivia_new(unsigned tones) noexcept {
    if (tones != 8 && tones != 16) return nullptr;
    try {
        auto rx = std::make_unique<Rx>();
        rx->modem.Tones = tones;
        rx->modem.Bandwidth = 500;
        rx->modem.SyncThreshold = 9;
        rx->modem.FirstCarrierMultiplier = (1500 - 250 * (1.0 - 0.5 / tones)) / 500;
        rx->modem.InputSampleRate = 12000;
        if (rx->modem.Preset() < 0) {
            return nullptr;
        }
        return rx.release();
    } catch (...) {
        return nullptr;
    }
}

void tdigi_olivia_free(void *ptr) noexcept {
    delete static_cast<Rx *>(ptr);
}

int tdigi_olivia_push(void *ptr, const float *block, unsigned n,
                     unsigned char *output, unsigned capacity) noexcept {
    if (!ptr || !block || !output || n != 497) return -1;
    auto &rx = *static_cast<Rx *>(ptr);
    try {
        double peak = 0;
        const double channel = band_power(block, n, 1500, &peak);
        rx.pass = 0.85 * rx.pass + channel;
        // A valid MFSK symbol concentrates energy in a single narrow tone.
        // Sustained concentration supplements the upstream sync S/N lock:
        // a 500 Hz band of Gaussian noise can otherwise satisfy the guard.
        rx.tone_fraction = 0.9 * rx.tone_fraction + 0.1 * peak / (channel + 1e-12);
        rx.reference = 0.85 * rx.reference +
            0.5 * (band_power(block, n, 850) + band_power(block, n, 2150));
        // Upstream Process reads the input without modification.
        if (rx.modem.Process(block, n) < 0) return -1;
        unsigned char ch;
        unsigned written = 0;
        while (rx.modem.GetChar(ch) > 0) {
            if (ch != 0 && rx.modem.SignalToNoiseRatio() >= rx.modem.SyncThreshold && rx.tone_fraction > 0.22 && rx.pass > 2.5 * rx.reference + 0.01) {
                if (written == capacity) return -1;
                output[written++] = ch;
            }
        }
        return static_cast<int>(written);
    } catch (...) {
        return -1;
    }
}
}
