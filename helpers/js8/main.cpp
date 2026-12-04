// SPDX-License-Identifier: GPL-3.0-or-later
// RX-only adapter for JS8Call 2.2's upstream frame interpretation.
#include "decodedtext.h"
#include "varicode.h"
#include <QJsonDocument>
#include <QJsonObject>
#include <iostream>

int main(int argc, char **argv) {
    if (argc == 2 && QString(argv[1]) == "--version") {
        std::cout << "tdigi-js8-text 2.2.0 protocol 2\n";
        return 0;
    }
    if (argc == 4 && QString(argv[1]) == "--verify") {
        bool ok = false;
        const int bits = QString(argv[2]).toInt(&ok);
        if (!ok || (bits != 16 && bits != 32)) return 2;
        const int width = bits == 16 ? 3 : 6;
        const QString input = QString::fromUtf8(argv[3]).trimmed();
        if (input.size() <= width || input.at(input.size() - width - 1) != ' ') return 0;
        const QString body = input.left(input.size() - width - 1);
        const QString checksum = input.right(width);
        if (bits == 16 ? Varicode::checksum16Valid(checksum, body)
                       : Varicode::checksum32Valid(checksum, body)) {
            std::cout << body.toUtf8().toStdString();
        }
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
    const auto parts = decoded.directedMessage();
    const QString cmd = parts.size() >= 3 ? parts.at(2) : QString();
    const QJsonObject result{
        {"kind", int(decoded.frameType())},
        {"message", decoded.message()},
        {"compound", decoded.compoundCall()},
        {"from", parts.value(0)},
        {"to", parts.value(1)},
        {"command", cmd},
        {"extra", parts.mid(3).join(" ")},
        {"checksum", Varicode::isCommandChecksumed(cmd)},
        {"cq", decoded.isHeartbeat() && decoded.isAlt()},
    };
    std::cout << QJsonDocument(result).toJson(QJsonDocument::Compact).toStdString();
}
