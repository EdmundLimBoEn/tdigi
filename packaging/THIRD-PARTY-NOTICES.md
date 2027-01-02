# TDIGI desktop CI artifacts

TDIGI is GPL-3.0-or-later. The matching TDIGI source archive (including its
Cargo.lock and build scripts) is provided alongside each CI artifact.
RUST-NOTICES.html lists the target-specific locked Rust dependencies,
selected license terms and available crate license/copyright texts.
The source archive contains the pinned cargo-about recipe and allowlist.
The desktop global stop shortcut uses tauri-plugin-global-shortcut and
global-hotkey (Apache-2.0 OR MIT); their selected terms and transitive
dependency notices appear in RUST-NOTICES.html.
Serial control uses serialport 4.10.1 under MPL-2.0. Its source and license
are included in the Cargo dependency notices and corresponding-source pack.

The IC-7760 I/Q receiver uses nusb (Apache-2.0 OR MIT). On Windows and
macOS it can load user-installed vendor libraries using libloading (ISC).
TDIGI packages do not include Icom ExtIO or FTDI D3XX binaries.

QRZ Logbook integration uses keyring, reqwest, url and zeroize (MIT or
Apache-2.0) and rustls (Apache-2.0, ISC or MIT). RUST-NOTICES.html contains
their license texts and target-specific dependency notices.

Linux packages use system GTK/WebKitGTK, ALSA (LGPL-2.1-or-later; speaker audio), WSJT-X (jt9), SoapySDR (Boost Software License 1.0),
SoapyRTLSDR (MIT), and librtlsdr (GPL-2.0-or-later). The distribution supplies these components. The Debian recipe removes the
unused prebuilt GStreamer media plugin Tauri adds by default.

Windows speaker audio uses system WASAPI.

The portable AppImage and NSIS (tdigi-appimage-x86_64 and
tdigi-windows-x86_64) preserve the modified WS (formerly WSJT-X Improved)
3.2.0 build 260924 decoder as a separate process. Their profile-specific generated
notices include the pinned upstream WS copyright statement and identify
the actual native libraries and corresponding-source packs. System Evergreen
WebView2 remains a Windows prerequisite.
The AppImage includes ALSA (LGPL-2.1-or-later); its generated native notices
and corresponding-source pack identify the bundled library.

The Rust webview2-com-sys crate statically links Microsoft's
WebView2LoaderStatic.lib. Whether to accept that SDK loader as a platform
component or replace it with a source-built shim remains an open question for
Edmund before public release. These are unsigned CI packages, not releases.

When distributing GPL components, offer corresponding source for the
entire period the binaries are offered.

## Country/entity data

The Rust country lookup uses Jim Reisert AD1C's Big CTY, dated
30 November 2026, from https://www.country-files.com/big-cty/ (cty.dat
SHA-256 `8a965639f47286a58ef518c311f7c7fde8859ab473ae427c92cacb62813c2ca2`).
TDIGI derives the entity code table from the accompanying cty.csv. The
DX columns and New DXCC highlights share this lookup. WAE-only entries
are excluded from DXCC novelty. The original permission notice is in
`crates/tdigi-app/ui/cty.dat_copyright.txt` and reproduced below.

   Copyright © 1994-

   Permission is hereby granted, free of charge, to any person obtaining a
   copy of this software and associated documentation files (the
   “Software”), to deal in the Software without restriction, including
   without limitation the rights to use, copy, modify, merge, publish,
   distribute, sublicense, and/or sell copies of the Software, and to
   permit persons to whom the Software is furnished to do so, subject to
   the following conditions:

   The above copyright notice and this permission notice shall be included
   in all copies or substantial portions of the Software.

   THE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF ANY KIND, EXPRESS
   OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
   MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
   IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
   CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
   TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
   SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

JS8Call 2.2 and the TDIGI JS8 text adapter are optional, separately installed
GPL-3.0-or-later components (legacy decoder lib: GPL-3); see
`helpers/js8/README.md` for the exact source pin, build instructions and
distribution obligations. No JS8 decoder or adapter binaries are included in
the TDIGI packages.

The PSK31 Varicode table (crates/tdigi-core/src/text/varicode.txt) is from
fldigi's src/psk/pskvaricode.cxx, copyright (C) 2006 Dave Freese W1HKJ,
adapted from gmfsk; GPL-3.0-or-later. Source pin:
https://github.com/w1hkj/fldigi/tree/61b97f4133c488063f3de1795c894d22d5032e8a
The exact table and TDIGI receiver implementation are included in the
matching TDIGI source archive; the project LICENSE contains GPLv3.

TDIGI statically links the Vail CW decoder core (GPL-3.0-or-later).
Copyright (C) 2026 TheRealKamisama
https://github.com/TheRealKamisama/vail-decoder/tree/25cadbae0fcfae5ecbde5172b5342c24a9fceaf2

The matching TDIGI source archive contains the unmodified upstream src/
and LICENSE plus TDIGI's receiver.c adapter in crates/tdigi-core/vendor/vail/.
The TDIGI package LICENSE contains the GNU General Public License version 3.

The Olivia receiver includes eight pinned fldigi Jalocha headers (copyright
Pawel Jalocha 1999–2004 and David Freese W1HKJ 2019, GPL-3.0-or-later),
their COPYING, one portability patch and TDIGI's RX-only adapter in
`crates/tdigi-core/vendor/olivia/`. All corresponding source and build
instructions are in the TDIGI archive; see that directory's README.
The test waveform generator is not part of the shipped application.
