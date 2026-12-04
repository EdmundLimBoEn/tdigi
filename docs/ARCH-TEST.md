# Install and test TDIGI on Arch Linux

Target: Edmund's Arch ThinkPad with an RTL-SDR Blog V4 and passive antenna. TDIGI runs on the ThinkPad rather than on edserve.

**M0 scope:** install the desktop shell, observe its live backend heartbeat, and run a file replay. The shell has no native USB device picker or spectrum yet. M2 adds SoapySDR and native receiver controls; M4 adds the full activity feed and waterfall. Do not interpret a successful M0 replay as a physical radio test.

## Install the native package

1. Record your OS and kernel versions with `uname -a`, and the Git SHA of the CI build you intend to test. Perform a full system upgrade:

	```sh
	sudo pacman -Syu
	sudo pacman -S --needed base-devel git
	```

2. Arch Extra does not provide wsjtx as of the 4 December 2026 design check. Build the two reviewed AUR recipes in dependency order. Run makepkg as your normal user, not root. Review the pinned PKGBUILDs and install their declared repository dependencies with pacman.

	```sh
	git clone https://aur.archlinux.org/qt5-websockets.git
	git -C qt5-websockets checkout 5d1816fa8a45120e25d4f5b1e9a0b3b169c84c63
	(cd qt5-websockets && makepkg --cleanbuild --syncdeps --install)

	git clone https://aur.archlinux.org/wsjtx.git
	git -C wsjtx checkout 7626071f8d0749a9e129777aaa63e27d29f1b1a1
	(cd wsjtx && makepkg --cleanbuild --syncdeps --install)

	command -v jt9 ft8sim
	```

	Use the installed system wsjtx for jt9. If you already have packages built from these recipes, you do not need to rebuild them.

3. Download `tdigi-arch-x86_64` from the completed `desktop` GitHub Actions workflow for this revision. Extract the artifact, then run:

	```sh
	sha256sum -c SHA256SUMS
	pacman -Qlp ./tdigi-desktop-*.pkg.tar.zst
	sudo pacman -U ./tdigi-desktop-*.pkg.tar.zst
	pacman -Qk tdigi-desktop
	ldd "$(command -v tdigi-desktop)"
	```

	There must be no missing libraries in the ldd output. The artifact also contains the PKGBUILD and `tdigi-0.1.0.tar.gz`, a checksum-verified source archive for the exact tested revision. To build locally instead, run `makepkg --syncdeps --install` from the directory containing that recipe and archive.

4. Launch `tdigi-desktop` or use the TDIGI application menu entry. Confirm that the permanent receive-only banner is visible and that the heartbeat advances once a second. Close the window and confirm the app exits.

The packages and checksum files are unsigned CI artifacts, not release installers. See the [signing and distribution decisions](DECISIONS.md).

## Run a replay

Use a checked-out copy of the matching TDIGI source revision or the extracted source archive. Rust 1.100.1 and system wsjtx must be available to generate the test fixture.

From the source directory, export the generated IQ fixture to a new or empty directory:

```sh
TDIGI_FIXTURE_DIR="$PWD/demo-iq" cargo +1.100.1 test --locked -p tdigi-cli \
	--release --test replay replay_expected_messages -- --exact
tdigi-desktop --replay "$PWD/examples/m1-file.yaml"
```

The YAML resolves its IQ path relative to the YAML itself. The receiver should reach the finished phase without an error. Closing or stopping a running replay cancels the decoder. See [M1](M1.md) for the two expected test messages and the equivalent CLI invocation. The complete feed and waterfall are M4 work.

On Ubuntu 24.04, download the `tdigi-deb-x86_64` artifact, verify its SHA256SUMS, and install with `sudo apt install ./TDIGI_*.deb` (use the actual artifact filename). System packages supply GTK/WebKitGTK and wsjtx. The Debian package does not include the native SoapySDR adapter. AppImage distribution is deferred pending a bundled-library source and notice audit.

## Reproduce the desktop smoke test on Ubuntu or Debian

Install these development and display dependencies on Debian 12 or 13 or Ubuntu 24.04 amd64:

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
	build-essential pkg-config ca-certificates curl wget file \
	libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libdbus-1-dev libayatana-appindicator3-dev \
	librsvg2-dev wsjtx python3 xvfb xauth dbus-daemon \
	imagemagick fonts-dejavu-core libgl1-mesa-dri
rustup toolchain install 1.100.1 --profile minimal --component rustfmt --component clippy
cargo +1.100.1 install tauri-cli --version '=2.13.0' --locked
```

Build with embedded UI assets and use the headless test:

```sh
cargo +1.100.1 build --locked --release -p tdigi-app --features custom-protocol
scripts/smoke-ui.sh --app "$PWD/target/release/tdigi-desktop"
```

The M0 test launches the real app in Xvfb and checks increasing DOM heartbeat values, replay completion, and ordinary window close while a real jt9 child is active; it verifies child and temporary-directory cleanup. To build the Debian package, run the following from the repository root:

```sh
cargo +1.100.1 install cargo-about --version 0.9.3 --locked --features cli
bash packaging/generate-notices.sh linux
(cd crates/tdigi-app && cargo +1.100.1 tauri build --ci --bundles deb --config ../../packaging/tauri-bundle.json -- --locked)
mkdir -p dist/deb
packaging/deb/system-only.sh target/release/bundle/deb/TDIGI_0.1.0_amd64.deb dist/deb/TDIGI_0.1.0_amd64.deb
```

Only distribute the repacked .deb: the script removes the unused native GStreamer asset plugin that Tauri automatically bundles and rejects any other extra native executable.

M2 adds `libsoapysdr-dev` for native device builds, and `soapysdr-tools soapysdr-module-rtlsdr rtl-sdr` for the RTL hardware test.

## Prepare the RTL-SDR for M2

These steps qualify the host driver independently of the desktop app. They require the real dongle. Do not expect them to qualify the M0 shell's native USB support.

1. Install the Extra packages after a full upgrade:

	```sh
	sudo pacman -Syu --needed rtl-sdr soapysdr soapyrtlsdr
	```

	The design inspected Arch Extra's rtl-sdr 1:2.0.3-1, soapysdr 0.9.0-1 and soapyrtlsdr 0.3.4-2 on 4 December 2026. The Soapy RTL module is under `/usr/lib/SoapySDR/modules0.9/` and links the matching system libSoapySDR and librtlsdr. The [tagged Osmocom driver](https://github.com/osmocom/rtl-sdr/blob/v2.0.3/src/tuner_r82xx.c#L1138-L1145) recognizes Blog V4 and V4L. The AUR rtl-sdr-blog package provides and conflicts with rtl-sdr; do not install both.

2. Connect the passive antenna and dongle. Bias tee stays off. Inspect the USB node permissions and ACL. The packaged `10-rtl-sdr.rules` grants access to common Realtek USB IDs through the `rtlsdr` group and `uaccess` tag. The package creates the group through sysusers. If access fails, add yourself to the group, log out and back in, then reconnect the dongle:

	```sh
	sudo usermod -aG rtlsdr "$USER"
	```

3. Close other SDR processes. Use `lsusb -t` to see whether the DVB kernel driver has claimed the dongle. Arch's rtl-sdr package ships `/usr/lib/modprobe.d/rtlsdr.conf` with the `dvb_usb_rtl28xxu` blacklist. Reboot or reconnect the dongle if the module was already bound. Only if the packaged blacklist entry is missing and DVB is claiming the device, add a local entry under `/etc/modprobe.d/` and reboot. See the [rtl-sdr package file list](https://archlinux.org/packages/extra/x86_64/rtl-sdr/files/).

4. Run the following as your signed-in user. Stop rtl_test with Ctrl-C before probing the same device.

	```sh
	rtl_test -s 2048000
	SoapySDRUtil --info
	SoapySDRUtil --find="driver=rtlsdr"
	SoapySDRUtil --probe="driver=rtlsdr,serial=<actual>"
	```

	Replace `<actual>` with the discovered serial. Record the USB identity, driver, gain range, sample rates and RF ranges. Use normal tuner mode for the V4. SoapyRTLSDR 0.3.4 recognizes the exact V4 product string when advertising the HF range, while librtlsdr 2.0.3 supports both V4 and V4L. The M2 adapter must account for this difference and verify tuning readback before accepting HF reception. See the [tagged SoapyRTLSDR frequency-range implementation](https://github.com/pothosware/SoapyRTLSDR/blob/soapy-rtlsdr-0.3.4/Settings.cpp#L400-L499).

5. Check `timedatectl status` or your NTP client's sync status. The PC's UTC clock should be accurate to within one second for FT8.

For current live reception using a separately operated rtl_tcp receiver and the CLI, follow the [M1 live receiver test](M1.md#live-rtl-sdr-hardware-test-pending). After M2 lands, select the discovered device in TDIGI and use the normal tuner profile. Start with a passive antenna, bias tee off, 2.048 MS/s and auto gain. The target RF center is 14.050 MHz with a +24 kHz USB offset, giving a 14.074 MHz dial. If quiet, try 7.050 MHz with the same offset for 7.074 MHz. Stop the session before changing settings, then restart with a supported manual gain if needed.

For the M2/M4 physical qualification, observe four or more complete UTC slots on an active band. Compare observations with a same-band public KiwiSDR, WebSDR or PSKReporter and note the remote location and time. Propagation and reporting delay mean remote observations are not an exact golden list for a local receiver.

## Report results

Send the following with the M0 test:

- Arch version and kernel, package build SHA and checksum result.
- Whether the window launched, the heartbeat advanced, and a replay finished.
- Screenshot and any error messages. If the launch fails, include the ldd output.

After M2/M4, also send the driver and module versions, USB identity and probe result. Include receiver settings, RF center and dial, UTC intervals, sample and decoder counters, and observed messages with DF, SNR and DT. State the antenna and gain used, and include the remote comparison and screenshot. If no reception occurs, send those same details and a file-replay sanity check.

No physical-radio qualification is implied by CI.
