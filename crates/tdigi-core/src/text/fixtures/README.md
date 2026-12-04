# Olivia sideband fixture pairs

Signed interleaved I/Q bytes (24 ksample/s, source center 14.100 MHz,
dial offset +7000 Hz) derived from the independent pinned fldigi
fixture generator, with analytic Hilbert conversion to USB and
conjugation for the LSB negative. Payload: `CQ TEST 73`. Both profiles
are committed so the ordinary test suite catches a reversed USB slicer.

Reproduce from the repository root:

```sh
c++ -std=c++14 -O2 -Icrates/tdigi-core/vendor/olivia scripts/olivia-fixture.cpp -o /tmp/tdigi-olivia-fixture
mkdir -p /tmp/tdigi-olivia-fixtures/examples
python3 scripts/olivia-smoke-fixture.py /tmp/tdigi-olivia-fixtures /tmp/tdigi-olivia-fixture --iq8
```

The resulting `.iq8` files contain only generated receive test samples.


`channel-noise.iq8` is the independent Astra review's 60-second
Gaussian noise control band-limited to the 500 Hz channel, quantized
to signed IQ bytes, at the same sample rate and dial. It is replayed
through the same USB slicer and both Olivia receivers. The separate
in-tree seeded Gaussian test provides a reproducibly generated audio
control as well.
