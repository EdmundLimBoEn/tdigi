# TDIGI desktop CI artifacts

TDIGI is GPL-3.0-or-later. The matching TDIGI source archive (including its
Cargo.lock and build scripts) is provided alongside each CI artifact.
RUST-NOTICES.html lists the target-specific locked Rust dependencies,
selected license terms and available crate license/copyright texts.
The source archive contains the pinned cargo-about recipe and allowlist.

Linux packages use system GTK/WebKitGTK, WSJT-X (jt9), SoapySDR (Boost Software License 1.0),
SoapyRTLSDR (MIT), and librtlsdr (GPL-2.0-or-later). The distribution supplies these components. The Debian recipe removes the
unused prebuilt GStreamer media plugin Tauri adds by default. The portable AppImage uses its own generated native-library notices.

The AppImage and NSIS preserve the WS decoder as a separate process. Their
profile-specific generated notices and corresponding-source packs identify the
modified WS 3.2.0 build 260924 and the actual native libraries shipped.
System Evergreen WebView2 remains a Windows prerequisite.

The Rust webview2-com-sys crate statically links Microsoft's
WebView2LoaderStatic.lib. Whether to accept that SDK loader as a platform
component or replace it with a source-built shim remains an open question for
Edmund before public release. These are unsigned CI packages, not releases.

When distributing GPL components, offer corresponding source for the
entire period the binaries are offered.
