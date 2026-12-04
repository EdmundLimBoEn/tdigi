// SPDX-License-Identifier: GPL-3.0-or-later
// Test-only offline frame generator. Never included in the receive helper.
#include "varicode.h"
#include <iostream>

int main() {
    auto directed = [](QString text, QString sender) {
        QString to, cmd, num;
        bool compound;
        int count = 0;
        return Varicode::packDirectedMessage(text, sender, &to, &compound, &cmd, &num, &count);
    };
    const QString body = "RECEIVE ONLY TEST";
    const auto checksum = Varicode::checksum16(body);
    int used = 0;
    std::cout << directed("K2ABC MSG RECEIVE ONLY TEST", "K1ABC").toStdString() << '\n';
    std::cout << Varicode::packDataMessage(body + " " + checksum, &used).toStdString() << '\n';
    std::cout << Varicode::packCompoundMessage("`K1ABC/P FN42", nullptr).toStdString() << '\n';
    std::cout << Varicode::packCompoundMessage("`K2ABC/P ACK", nullptr).toStdString() << '\n';
    std::cout << checksum.toStdString() << '\n';
}
