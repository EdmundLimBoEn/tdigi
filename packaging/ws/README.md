# TDIGI's separately built WS decoder

WS (formerly WSJT-X Improved), stable release 3.2.0 build 260924, licensed
GPL-3.0-or-later (upstream COPYING, AUTHORS, README and licence statement
included). [Upstream source](https://sourceforge.net/projects/wsjt-x-improved/files/WS_v3.2.0/Source%20code/ws-3.2.0_260924.tgz/download)
is identified by size and SHA-256 in inputs.lock.json.

The source pack selects the ordinary FT8 and FT4 object closure (identified by
GNU linker maps, plus module/include dependencies). A separate file-only driver
preserves 41/47/50 FT8 passes and FT4 output. It does not run shared memory,
multi-mode/GUI decoding, SuperFox or hardware/audio output. Reference waveform
generation is required internally for subtraction. The adapter can also write
FT8 and FT4 PCM to a file for transmit preparation. The simulator targets are
optional and are not installed or distributed as binaries.

The source pack replaces upstream jt9.f90 and decoder.f90 with a smaller
adapter, removes the unused bessi0 function and shmem interface, omits
SuperFox and other unneeded sources, and replaces indexx and shell with a new
stable mergesort authored independently for TDIGI under GPL-3.0-or-later.
Its algorithm is the standard bottom-up merge (iteratively combine adjacent
sorted runs, using O(n) auxiliary storage). No Numerical Recipes implementation
is included. The original file digests and exact selected upstream files are
recorded in source-inventory.json. The source pack contains modified sources
and the patch materials. The original upstream mixed archive is not part of
the distributed pack.

## Receive payloads

With `TDIGI_PAYLOAD77=1`, the driver appends a space and 77 ASCII bits to
each ordinary 64-column FT8 or FT4 row. They are the validated, unscrambled
payload supplied to `unpack77`. AP passes 7 and 8 have no such payload and
keep their original format. The file driver runs one decoder at a time.
In this mode, hashed decodes use the payload as their duplicate key so two
different hashes printed as `<...>` remain distinct. The FT8 filter also
allows valid rover and TU contest exchanges. With the variable unset,
the original output and filtering apply.

## Offline rebuild

Install GCC/G++/gfortran, CMake 3.22+, Ninja, Python 3, Boost headers, FFTW
single precision with threads, and OpenMP. From this source pack:

```sh
cmake -S . -B build -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build build --parallel
ctest --test-dir build --output-on-failure
```

Build on native MinGW/UCRT64 for Windows, or Jammy for Linux. This produces
jt9[.exe] and the GNU linker map jt9.map; package scripts select the necessary
dynamic libraries, with their corresponding upstream sources. To replace a
decoder, stop TDIGI, replace its bundled jt9 and any matching private libraries,
then restart. A system-installed WS decoder remains a separate user-provided
fallback. Distribution of the compiled decoder requires equivalent access to
this matching source pack and the native dependency sources, as carried in
the CI package's source materials.
