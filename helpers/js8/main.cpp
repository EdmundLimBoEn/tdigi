// SPDX-License-Identifier: GPL-3.0-or-later
// RX-only adapter for JS8Call 2.2's upstream frame interpretation.
#include "decodedtext.h"
#include "varicode.h"
#include <iostream>

int main(int argc, char **argv) {
    if (argc == 2 && QString(argv[1]) == "--version") {
        std::cout << "tdigi-js8-text 2.2.0\n";
        return 0;
    }
    if (argc != 4) return 2;
    bool ok = false;
    int flags = QString(argv[1]).toInt(&ok);
    if (!ok || flags < 0 || flags > 7) return 2;
    int speed = QString(argv[2]).toInt(&ok);
    if (!ok || (speed != 0 && speed != 1 && speed != 2 && speed != 4)) return 2;
    QString frame(argv[3]);
    if (frame.size() != 12) return 2;
    DecodedText decoded(frame, flags, speed);
    if (decoded.frameType() == Varicode::FrameUnknown) return 0;
    std::cout << int(decoded.frameType()) << '\n' << decoded.message().toUtf8().toStdString();
}
