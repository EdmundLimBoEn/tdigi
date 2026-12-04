#!/usr/bin/env python3
"""Shared notice profile definitions and pinned WS attribution."""
import argparse
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent
WS_NAME = "WS (formerly WSJT-X Improved)"
WS_VERSION = "3.2.0 build 260924"
PROFILES = {
    "native": "Linux packages use system GTK/WebKitGTK, WSJT-X (jt9), SoapySDR (Boost Software License 1.0), SoapyRTLSDR (MIT), and librtlsdr (GPL-2.0-or-later). The distribution supplies these components. The Debian recipe removes the unused prebuilt GStreamer media plugin Tauri adds by default.",
    "appimage": "tdigi-appimage-x86_64",
    "windows": "tdigi-windows-x86_64",
}


def ws_copyright(data):
    pinned = json.loads((ROOT / "ws/source-inventory.json").read_text())["files"]["doc/common/license.adoc"]
    assert hashlib.sha256(data).hexdigest() == pinned, "WS attribution differs from pinned source"
    text = data.decode("utf-8")
    start = text.index("*The algorithms, source code")
    end = text.index("WSJT Development Group.*", start) + len("WSJT Development Group.*")
    return " ".join(text[start:end].replace("_{prog}_", WS_NAME).split())


def overview():
    return f"""# TDIGI desktop CI artifacts

TDIGI is GPL-3.0-or-later. The matching TDIGI source archive (including its
Cargo.lock and build scripts) is provided alongside each CI artifact.
RUST-NOTICES.html lists the target-specific locked Rust dependencies,
selected license terms and available crate license/copyright texts.
The source archive contains the pinned cargo-about recipe and allowlist.

{PROFILES["native"]}

The portable AppImage and NSIS ({PROFILES["appimage"]} and
{PROFILES["windows"]}) preserve the modified {WS_NAME}
{WS_VERSION} decoder as a separate process. Their profile-specific generated
notices include the pinned upstream WS copyright statement and identify
the actual native libraries and corresponding-source packs. System Evergreen
WebView2 remains a Windows prerequisite.

The Rust webview2-com-sys crate statically links Microsoft's
WebView2LoaderStatic.lib. Whether to accept that SDK loader as a platform
component or replace it with a source-built shim remains an open question for
Edmund before public release. These are unsigned CI packages, not releases.

When distributing GPL components, offer corresponding source for the
entire period the binaries are offered.
"""


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    path = ROOT / "THIRD-PARTY-NOTICES.md"
    if args.check:
        assert path.read_text() == overview(), "Regenerate with python3 packaging/notices.py"
    else:
        path.write_text(overview(), encoding="utf-8")
