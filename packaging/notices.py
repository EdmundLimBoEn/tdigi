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
    "native": "Linux packages use system GTK/WebKitGTK, ALSA (LGPL-2.1-or-later; speaker audio), WSJT-X (jt9), SoapySDR (Boost Software License 1.0),\nSoapyRTLSDR (MIT), and librtlsdr (GPL-2.0-or-later). The distribution supplies these components. The Debian recipe removes the\nunused prebuilt GStreamer media plugin Tauri adds by default.\n\nWindows speaker audio uses system WASAPI.",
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
    cty_notice = (ROOT.parent / "crates/tdigi-app/ui/cty.dat_copyright.txt").read_text(encoding="utf-8").rstrip()
    return f"""# TDIGI desktop CI artifacts

TDIGI is GPL-3.0-or-later. The matching TDIGI source archive (including its
Cargo.lock and build scripts) is provided alongside each CI artifact.
RUST-NOTICES.html lists the target-specific locked Rust dependencies,
selected license terms and available crate license/copyright texts.
The source archive contains the pinned cargo-about recipe and allowlist.
Serial control uses serialport 4.10.1 under MPL-2.0. Its source and license
are included in the Cargo dependency notices and corresponding-source pack.

QRZ Logbook integration uses keyring, reqwest, url and zeroize (MIT or
Apache-2.0) and rustls (Apache-2.0, ISC or MIT). RUST-NOTICES.html contains
their license texts and target-specific dependency notices.

{PROFILES["native"]}

The portable AppImage and NSIS ({PROFILES["appimage"]} and
{PROFILES["windows"]}) preserve the modified {WS_NAME}
{WS_VERSION} decoder as a separate process. Their profile-specific generated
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

The Rust country lookup also includes Jim Reisert AD1C's Big CTY, dated
30 November 2026, from https://www.country-files.com/big-cty/ (cty.dat
SHA-256 `8a965639f47286a58ef518c311f7c7fde8859ab473ae427c92cacb62813c2ca2`).
TDIGI derives the entity code table from the accompanying cty.csv. The
permission notice below matches the one included with that distribution.

The receive-activity entity lookup uses the AD1C CTY data distributed in the
pinned WS 3.2.0 source (cty.dat SHA-256
`9035018118c2402537d989583feb8d3f724203bd7da96b21804329c0270e95e7`).
TDIGI retains prefixes and exact exceptions for entity identification only;
the WAE-only entries are excluded from DXCC novelty. The original notice is
in `crates/tdigi-app/ui/cty.dat_copyright.txt` and reproduced below.

{cty_notice}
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
