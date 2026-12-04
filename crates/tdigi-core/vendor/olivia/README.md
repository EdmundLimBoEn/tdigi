# fldigi Olivia receiver source

Pinned upstream: https://github.com/w1hkj/fldigi/tree/61b97f4133c488063f3de1795c894d22d5032e8a
Eight headers from `src/include/jalocha/`, by Pawel Jalocha (1999–2004)
and David Freese W1HKJ (2019), retained with their original notices. GPL-3.0-or-later
as distributed by fldigi, whose COPYING is included here.

Portability patch: use std::vector instead of a non-standard variable-length
array in SoftDecode_Test. TDIGI compiles only the MFSK_Receiver instantiation
behind a private RX-only interface. Transmitter template code in the original
headers is not instantiated in the application. The independent generator
in scripts/olivia-fixture.cpp is for test files only and not compiled into or
distributed as a TDIGI binary.

The exact corresponding source and build recipe are in the TDIGI source
archive distributed alongside package artifacts. No separate runtime or
external audio device is required for Olivia.
