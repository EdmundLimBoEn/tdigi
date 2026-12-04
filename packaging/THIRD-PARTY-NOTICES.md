# TDIGI desktop CI artifacts

TDIGI is GPL-3.0-or-later. The matching TDIGI source archive (including its
Cargo.lock and build scripts) is provided alongside each CI artifact.
RUST-NOTICES.html lists the target-specific locked Rust dependencies,
selected license terms and available crate license/copyright texts.
The source archive contains the pinned cargo-about recipe and allowlist.

Linux packages use system GTK/WebKitGTK, WSJT-X (jt9), SoapySDR (Boost Software License 1.0),
SoapyRTLSDR (MIT), and librtlsdr (GPL-2.0-or-later). The distribution supplies these components. The Debian recipe removes the
unused prebuilt GStreamer media plugin Tauri adds by default. AppImage distribution is deferred
until its bundled native-library matching-source and notice audit is complete.

Windows packages require operator-installed WSJT-X and system Evergreen
WebView2. Neither is bundled. The decoder and its DLL dependencies are used
only in CI scratch space; redistribution is deferred until the MSYS2, Qt and
FFTW corresponding-source and notice audit is complete.

The Rust webview2-com-sys crate statically links Microsoft's
WebView2LoaderStatic.lib. Whether to accept that SDK loader as a platform
component or replace it with a source-built shim remains an open question for
Edmund before public release. These are unsigned CI packages, not releases.

When distributing GPL components, offer corresponding source for the
entire period the binaries are offered.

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

The Olivia receiver includes eight pinned fldigi Jalocha headers (copyright
Pawel Jalocha 1999–2004 and David Freese W1HKJ 2019, GPL-3.0-or-later),
their COPYING, one portability patch and TDIGI's RX-only adapter in
`crates/tdigi-core/vendor/olivia/`. All corresponding source and build
instructions are in the TDIGI archive; see that directory's README.
The test waveform generator is not part of the shipped application.
