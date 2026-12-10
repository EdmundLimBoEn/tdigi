# Tester guide

<!-- pending: Edmund wording -->

These builds are for testing. The `tester-draft` workflow builds Linux and Windows packages for verification only. It does not upload or distribute them. If the maintainer later authorizes distribution, extract the complete package, including its source packs and notices. The artifact and installer
names contain a version such as `0.1.0-0123456789ab-tester`; the hexadecimal
part identifies the source commit. The build does not create a GitHub Release.

## Install and start

<!-- pending: Edmund wording -->

### Linux

The artifact contains an x86-64 AppImage. In a terminal in the extracted
artifact directory, check its files and start it:

```sh
sha256sum -c SHA256SUMS
chmod +x TDIGI-*-x86_64.AppImage
./TDIGI-*-x86_64.AppImage
```

If FUSE is unavailable, consult your distribution's AppImage instructions.
If WebKit cannot start because the host restricts user namespaces, see the
[AppImage sandbox notes](../packaging/appimage/README.md#webkit-sandbox-on-linux).
The tester AppImage bundles the decoder. It does not enable the Soapy feature;
use a supported network or file source. No tester `.deb` is produced.

### Windows

The artifact contains an unsigned x86-64 NSIS installer. To check the installer
in PowerShell, compare the result below with its entry in `SHA256SUMS`:

```powershell
Get-FileHash .\TDIGI*-setup.exe -Algorithm SHA256
```

Run the installer for the current user, then start TDIGI from the Start menu.
The installer requires the Microsoft Edge WebView2 Runtime already installed.
Windows SmartScreen may warn because the installer is unsigned. Confirm that
the file came from the maintainer and that its checksum matches
before deciding whether to run it. The installer bundles the decoder. It does
not enable SoapySDR.

## Receive and decode

<!-- pending: Edmund wording -->

The desktop can receive recorded I/Q, `rtl_tcp`, KiwiSDR, and Web-888 streams.
It decodes FT8, FT4, CW, RTTY, PSK31 and Olivia. JS8 receive requires the separate JS8 helper. The automated replay tests cover fixtures; public
receivers and physical radio reception still need field testing. Synchronize
the computer clock for live FT8 and FT4. See [WebSDR inputs](WEBSDR.md) for
server constraints and [M1 quick start](M1.md) for file and `rtl_tcp` setup.

The IC-7760 desktop driver has simulator coverage, but the physical radio,
USB Main/Sub audio mapping, and dedicated I/Q port are unverified. Follow the
[IC-7760 hardware checklist](radios/IC-7760-CHECKLIST.md): listen first, then
use a dummy load at low power for any separate hardware transmit testing.
The rigctld CAT adapter has mock and Hamlib dummy-rig tests, but it is not
connected to the desktop and has not been tested with a radio. Other radio
models in the [radio matrix](RADIOS.md) are candidates, not verified TDIGI
support. SoapySDR device support in native Linux packages also needs hardware
qualification and is not included in these tester artifacts.

## Transmit status

<!-- pending: Edmund wording -->

The desktop is receive-only and has no transmit controls. The separate core
transmit coordinator starts disabled. It requires explicit enablement and a
non-empty station callsign before scheduling, checks waveform and timing, and
attempts to stop audio and release PTT on stop, failure, or watchdog timeout.
An unconfirmed release remains a fault. These core gates have automated tests,
not radio qualification, and they do not provide a desktop transmit workflow.
A lost control connection cannot guarantee that a physical radio unkeys. See
the [transmit test plan](TX-TEST-PLAN.md).

## Collect diagnostics and report a problem

<!-- pending: Edmund wording -->

The desktop does not provide a dedicated log file. On Linux, start the AppImage
from a terminal and capture any available diagnostics:

```sh
./TDIGI-*-x86_64.AppImage >tdigi.log 2>&1
```

On Windows, record the displayed error and attach a screenshot. A Windows GUI
build may not attach its standard output to a terminal, so a log file is not
guaranteed. Include the tester version, operating system, receiver model and
connection, steps to reproduce, expected and actual results, and the time of
the failure. Remove personal information and secrets from files and screenshots.
Send the report through the project's GitHub issue tracker or to the maintainer.

## macOS

<!-- pending: Edmund wording -->

macOS is future work. It needs macOS CI, a DMG, signing and notarisation,
audio and serial checks, and D3XX and SoapySDR platform and licence review.
No macOS tester artifact is produced by this workflow.
