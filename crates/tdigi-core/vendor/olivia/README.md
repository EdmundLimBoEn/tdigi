# fldigi Olivia modem source

Pinned upstream: https://github.com/w1hkj/fldigi/tree/61b97f4133c488063f3de1795c894d22d5032e8a
Eight headers from `src/include/jalocha/`, by Pawel Jalocha (1999–2004)
and David Freese W1HKJ (2019), retained with their original notices. GPL-3.0-or-later
as distributed by fldigi, whose COPYING is included here.

Portability patch: use std::vector instead of a non-standard variable-length
array in SoftDecode_Test. The C++ adapter instantiates MFSK_Receiver and
MFSK_Transmitter for the supported profiles. Both use a tuned 1500 Hz audio
center. The separate waveform and upstream receive checks in
scripts/olivia-fixture.cpp and scripts/olivia-reference.cpp run offline.
Neither test binary ships with TDIGI.

The exact corresponding source and build recipe are in the TDIGI source
archive distributed alongside package artifacts. No separate runtime or
external audio device is required for Olivia.
