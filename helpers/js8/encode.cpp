// SPDX-License-Identifier: GPL-3.0-or-later
// File-free adapter to JS8Call 2.2's message, LDPC and Costas encoders.
#include "varicode.h"
#include <iostream>

extern "C" void genjs8_(const char *, int *, const char *, int *, int *, char *,
                        signed char *, int *, size_t, size_t, size_t);

int main(int argc, char **argv) {
    if (argc != 4) return 2;
    bool ok = false;
    int speed = QString(argv[1]).toInt(&ok);
    if (!ok || (speed != 0 && speed != 1 && speed != 2 && speed != 4)) return 2;
    QString sender(argv[2]), message(argv[3]);
    if (sender.isEmpty() || message.isEmpty() || message.size() > 120) return 2;
    auto frames = Varicode::buildMessageFrames(sender, "", "", message, false, false, speed);
    if (frames.isEmpty() || frames.size() > 12) return 2;
    std::cout << "tdigi-js8-encode 2.2.0 1\n";
    for (auto frame : frames) {
        if (frame.first.size() != 12) return 2;
        auto token = frame.first.leftJustified(22).toLatin1();
        int costas = speed == 0 ? 1 : 2;
        int contest = 0, tones[79] = {};
        signed char bits[87] = {};
        char sent[22] = {};
        genjs8_(token.constData(), &costas, "      ", &contest, &frame.second, sent,
                bits, tones, 22, 6, 22);
        for (int tone : tones) std::cout << tone;
        std::cout << '\n';
    }
}
