# New user-facing strings

Bundle/jt9 adds no application UI, installer-page, or marketing strings. The
existing effective decoder path and decoder discovery error report the
selected executable or missing external decoder. The private file-only jt9
has the following command-line diagnostics, which can surface in a decoder
failure report.

| File | Literal | Purpose | Edmund's replacement/status |
| --- | --- | --- | --- |
| `packaging/ws/patches/jt9.f90` | `Usage: jt9 -8\|-5 [-p period] [-d depth] [-w patience] [-m threads] [-a dir] [-t dir] slot.wav` | CLI help | Pending |
| `packaging/ws/patches/jt9.f90` | `Missing option argument` | Missing decoder parameter | Pending |
| `packaging/ws/patches/jt9.f90` | `Unsupported decoder option` | Reject unsupported modes/arguments | Pending |
| `packaging/ws/patches/jt9.f90` | `FT8 (-8) or FT4 (-5) and WAV file required` | Require receive mode and a file | Pending |
| `packaging/ws/patches/jt9.f90` | `Invalid period` | Reject mode/period mismatch | Pending |
| `packaging/ws/patches/jt9.f90` | `Invalid decoder option` | Reject invalid decoder options | Pending |
| `packaging/ws/patches/jt9.f90` | `FFTW thread initialization failed` | FFTW initialization diagnostic | Pending |
| `packaging/ws/patches/jt9.f90` | `Expected mono PCM16 12 kHz WAV` | Reject unsupported audio format | Pending |
