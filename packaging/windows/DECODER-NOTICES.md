# WSJT-X decoder bundle (Windows CI only)

The bundled decoder is WSJT-X 3.0.2 `jt9.exe`, copyright the WSJT-X project
and contributors, licensed under GPL-3.0-or-later (see upstream COPYING and
AUTHORS included here). The files in decoder-manifest.json are extracted
unmodified from the official win64 installer. The manifest identifies the
release and cryptographic digest of every binary in the runtime closure.

The matching official WSJT-X source archive `wsjtx-3.0.2-src.tar.gz` and the
TDIGI source archive accompany the installer in the same CI artifact under
the same access and retention conditions. The source links and digests are
also recorded in decoder-manifest.json. Source is provided, not just an
offer to supply it later.

Runtime component origins and upstream licence references:

| Component | Upstream |
| --- | --- |
| Qt 5 Core | https://www.qt.io/licensing/open-source-lgpl-obligations |
| double-conversion | https://github.com/google/double-conversion/blob/master/LICENSE |
| FFTW | https://www.fftw.org/doc/License-and-Copyright.html |
| GCC runtimes | https://gcc.gnu.org/onlinedocs/libstdc++/manual/license.html |
| ICU | https://github.com/unicode-org/icu/blob/main/LICENSE |
| PCRE2 | https://github.com/PCRE2Project/pcre2/blob/master/LICENCE.md |
| MinGW-w64 winpthreads | https://www.mingw-w64.org/ |
| Zstandard | https://github.com/facebook/zstd/blob/dev/LICENSE |
| zlib | https://zlib.net/zlib_license.html |

These upstream links identify projects, not the exact runtime sources.
Identifying matching MSYS2 package versions and corresponding sources,
patches, build scripts and actual notices for every redistributed DLL
(including preserving LGPL and GCC runtime exception provisions) remains
a mandatory pre-release step; this inventory does not certify complete
runtime corresponding-source coverage.

Do not redistribute this test installer as a public release until that audit
and the Windows WebView2 platform-component decision are complete. To offer
a public binary without that source closure, use a build that requires an
operator-installed WSJT-X instead.
