// SPDX-License-Identifier: GPL-3.0-or-later
// File-free adapter for fldigi's Olivia modem.
#include <cmath>
#include <memory>
#include "pj_mfsk.h"

namespace {
double band_power(const float *block, int n, int center, int width, double *peak = nullptr) {
    double sum = 0;
    for (int freq = center - width/2; freq <= center + width/2; freq += 25) {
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

bool supported(unsigned tones, unsigned width) {
    return (tones == 8 && width == 250) || ((tones == 8 || tones == 16) && width == 500)
        || (tones == 32 && width == 1000);
}

double first_carrier(unsigned tones, unsigned width) {
    return (1500.0 - width * 0.5 * (1.0 - 0.5 / tones)) / 500.0;
}

struct Rx {
    int width;
    MFSK_Receiver<float> modem;
    double pass = 0, reference = 0, tone_fraction = 0;
};
}

extern "C" {
int tdigi_olivia_encode(unsigned tones, unsigned width, const unsigned char *text,
                        unsigned len, float *out, unsigned capacity) noexcept {
    if (!supported(tones, width) || !text || !out || !len || len > 120) return -1;
    try {
        MFSK_Transmitter<float> tx;
        tx.Default();
        tx.Tones = tones;
        tx.Bandwidth = width;
        tx.FirstCarrierMultiplier = first_carrier(tones, width);
        tx.OutputSampleRate = 12000;
        if (tx.Preset() < 0) return -1;
        tx.Start();
        // The receiver integrates four FEC blocks before releasing text.
        for (unsigned i = 0; i < 8 * tx.BitsPerSymbol; ++i)
            if (!tx.PutChar(0)) return -1;
        for (unsigned i = 0; i < len; ++i)
            if (!tx.PutChar(text[i])) return -1;
        for (unsigned i = 0; i < 6 * tx.BitsPerSymbol; ++i)
            if (!tx.PutChar(0)) return -1;
        tx.Stop();
        std::vector<double> block(tx.MaxOutputLen);
        unsigned written = 0;
        while (tx.Running()) {
            int count = tx.Output(block.data());
            if (count <= 0 || unsigned(count) > capacity - written) return -1;
            for (int i = 0; i < count; ++i) {
                if (!std::isfinite(block[i])) return -1;
                out[written++] = static_cast<float>(block[i]);
            }
        }
        return static_cast<int>(written);
    } catch (...) {
        return -1;
    }
}

void *tdigi_olivia_new(unsigned tones, unsigned width) noexcept {
    if (!supported(tones, width)) return nullptr;
    try {
        auto rx = std::make_unique<Rx>();
        rx->modem.Tones = tones;
        rx->width = width;
        rx->modem.Bandwidth = width;
        rx->modem.SyncThreshold = 9;
        rx->modem.FirstCarrierMultiplier = first_carrier(tones, width);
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
        const double channel = band_power(block, n, 1500, rx.width, &peak);
        rx.pass = 0.85 * rx.pass + channel;
        // A valid MFSK symbol concentrates energy in a single narrow tone.
        // Sustained concentration supplements the upstream sync S/N lock:
        // a 500 Hz band of Gaussian noise can otherwise satisfy the guard.
        rx.tone_fraction = 0.9 * rx.tone_fraction + 0.1 * peak / (channel + 1e-12);
        rx.reference = 0.85 * rx.reference +
            0.5 * (band_power(block, n, 1500 - rx.width - 150, rx.width) +
                   band_power(block, n, 1500 + rx.width + 150, rx.width));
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
