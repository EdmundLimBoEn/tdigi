# Install and test TDIGI on Arch Linux

Use the native Arch package on the ThinkPad with the RTL-SDR Blog V4 or V4 Lite and a passive antenna. A file replay checks the decoder installation. The live test below checks USB access, tuning and reception through the same application.

## Install the native package

1. Record your OS and kernel versions with `uname -a`, and the Git SHA of the CI build you intend to test. Perform a full system upgrade:

	```sh
	sudo pacman -Syu
	sudo pacman -S --needed base-devel git soapysdr soapyrtlsdr rtl-sdr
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
	sudo pacman -U ./tdigi-desktop-0.1.0-1-x86_64.pkg.tar.zst
	pacman -Qk tdigi-desktop
	ldd "$(command -v tdigi-desktop)"
	```

	There must be no missing libraries in the ldd output. The artifact also contains the PKGBUILD and `tdigi-0.1.0.tar.gz`, a checksum-verified source archive for the exact tested revision. To build locally instead, run `makepkg --syncdeps --install` from the directory containing that recipe and archive.

4. Launch `tdigi-desktop` or use the TDIGI application menu entry. Check for the SWL banner on startup and confirm that the heartbeat advances once a second. Close the window and confirm the app exits.

The packages and checksum files are unsigned CI artifacts, not release installers. See the [signing and distribution decisions](DECISIONS.md).

## Run a replay

Use a checked-out copy of the matching TDIGI source revision or the extracted source archive. Rust 1.100.1 and system wsjtx must be available to generate the test fixture.

From the source directory, export the generated IQ fixture to a new or empty directory:

```sh
TDIGI_FIXTURE_DIR="$PWD/demo-iq" cargo +1.100.1 test --locked -p tdigi-cli \
	--release --test replay replay_expected_messages -- --exact
tdigi-desktop --replay "$PWD/examples/m1-file.yaml"
```

The YAML resolves its IQ path relative to the YAML itself. The receiver should reach the finished phase without an error. Closing or stopping a running replay cancels the decoder. See [M1](M1.md) for the two expected test messages and the equivalent CLI invocation. The FT8 panel should show both golden messages with UTC and SGT slot times, and the shared spectrum should retain its final scanline. The All/CQ selector filters the decoded rows without changing the total counter.

To check both panels and shared-waterfall markers using the same generated
RF capture, run the combined fixture from the matching source revision:

```sh
fixture=$(mktemp -d)
TDIGI_COMBINED_FIXTURE_DIR="$fixture" cargo +1.100.1 test --locked -p tdigi-cli \
    --release --test replay combined_replay_exact_messages -- --exact
sed 's@../demo-iq/combined.cf32@combined.cf32@' examples/m3-ft8-ft4-file.yaml > "$fixture/replay.yaml"
tdigi-desktop --replay "$fixture/replay.yaml"
```

Expect two rows in FT8 (`CQ K1ABC FN42`, `K1ABC W9XYZ -12`) and two
in FT4 (`CQ K2ABC FN31`, `K2ABC W1XYZ -09`). The other panels show
Inactive. The 20 m chip and both markers should match the captured
frequencies. The SWL banner should remain visible throughout replay.
Arm and Stop controls can be visible, but replay cannot authorize a
transmission. Close the replay and choose the live source in Settings
before selecting another band.

On Ubuntu 24.04, download the `tdigi-deb-x86_64` artifact, verify its SHA256SUMS, and install with `sudo apt install ./TDIGI_*.deb` (use the actual artifact filename). The package enables native SoapySDR. System packages supply the RTL module, GTK/WebKitGTK, ALSA and wsjtx. The separate `tdigi-appimage-x86_64` artifact omits SoapySDR.

## Reproduce the desktop smoke test on Ubuntu or Debian

Install these development and display dependencies on Debian 12 or 13 or Ubuntu 24.04 amd64:

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
	build-essential pkg-config ca-certificates curl wget file \
	libgtk-3-dev libasound2-dev libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libdbus-1-dev libayatana-appindicator3-dev \
	librsvg2-dev libsoapysdr-dev wsjtx python3 xvfb xauth xdotool dbus-daemon \
	imagemagick fonts-dejavu-core libgl1-mesa-dri
rustup toolchain install 1.100.1 --profile minimal --component rustfmt --component clippy
cargo +1.100.1 install tauri-cli --version '=2.13.0' --locked
```

Build with embedded UI assets and use the headless test:

```sh
cargo +1.100.1 build --locked --release -p tdigi-app --features custom-protocol,soapy
scripts/smoke-ui.sh --app "$PWD/target/release/tdigi-desktop"
```

The smoke launches the real webview under Xvfb, waits for a terminal DOM observation, verifies the actual visible activity cells and max-pooled waterfall RGB against the M1 fixture oracle, and captures the still-mapped wide, 2.048 MS/s synthetic FT8/FT4/CW-carrier/AM-carrier spectrum window at 1440×900 as `tdigi-replay.png`, plus `tdigi-replay-comparison.png` (actual replay | mockup 1) in the printed output directory. It verifies configured slice markers and semantic mode tables against the golden actual replay, including an FT4-removed fixture, exact 40 m marker, hidden-Tune mutation, and a separate wide-spectrum capture with real sample-time history and signal/noise pixel contrast. It checks frozen-waterfall resizing, Settings keyboard focus wrapping, and completed-session attribution after selecting a different receiver. A paced synthetic localhost receiver measures delivered FPS, produced-but-skipped frames, delivered-but-undrawn frames and desktop process-tree CPU over at least five seconds; see `performance.json`. No connected radio is needed. It also tests a wrong-offset replay, invalid config, idle heartbeat and ordinary window close while a real jt9 child is active. CI includes the screenshot and JSON reports in `tdigi-native-linux-smoke` and in the Arch artifact under `smoke/`. To build the Debian package, run the following from the repository root:

```sh
cargo +1.100.1 install cargo-about --version 0.9.3 --locked --features cli
bash packaging/generate-notices.sh linux
(cd crates/tdigi-app && cargo +1.100.1 tauri build --ci --features soapy --bundles deb --config ../../packaging/tauri-bundle.json -- --locked)
mkdir -p dist/deb
packaging/deb/system-only.sh target/release/bundle/deb/TDIGI_0.1.0_amd64.deb dist/deb/TDIGI_0.1.0_amd64.deb
```

Only distribute the repacked .deb: the script removes the unused native GStreamer asset plugin that Tauri automatically bundles and rejects any other extra native executable.

For the RTL hardware test on Ubuntu or Debian, also install `soapysdr-tools soapysdr-module-rtlsdr rtl-sdr`.

## RTL-SDR Blog V4 / V4 Lite

Use Osmocom rtl-sdr 2.0.3 or newer (Arch dependency `rtl-sdr>=1:2.0.3`), or a compatible rtl-sdr-blog driver. The AUR recipe currently declares an unversioned `provides=(rtl-sdr)`. Use the Extra package to satisfy TDIGI’s versioned dependency with pacman. Both models use tuner mode with automatic 28.8 MHz HF upconversion and the bias tee off. Run `lsusb -d 0bda:2838` to find the shared Realtek USB ID. To distinguish the models, run `rtl_test -s 2048000` and compare the startup lines. Stop it with Ctrl-C before starting TDIGI.

| USB manufacturer / product | Expected tuner line | Expected model line |
| --- | --- | --- |
| `RTLSDRBlog / Blog V4` | `Found Rafael Micro R828D tuner` | `RTL-SDR Blog V4 Detected` |
| `RTLSDRBlog / Blog V4L` | `Found Rafael Micro R820T tuner` | `RTL-SDR Blog V4 Lite Detected` |

If the dongle is busy, close other SDR applications, run `lsmod | grep dvb_usb_rtl28xxu`, and check `lsusb -t` for the bound driver. If DVB has claimed the dongle, release it with `sudo modprobe -r dvb_usb_rtl28xxu`. Arch normally ships the blacklist in `/usr/lib/modprobe.d/rtlsdr.conf`. If the entry is missing, add this line to `/etc/modprobe.d/blacklist-rtlsdr.conf` and reconnect the dongle. [Arch package files](https://archlinux.org/packages/extra/x86_64/rtl-sdr/files/)

```conf
blacklist dvb_usb_rtl28xxu
```

SoapyRTLSDR 0.3.4 can report a 24 MHz lower limit for the V4 Lite. TDIGI's `include_blog_hf` includes the down-to-300 kHz tuner range for the matching USB identity. In Settings, check the model label, then start reception and verify the center-frequency readback. [SoapyRTLSDR frequency ranges](https://github.com/pothosware/SoapyRTLSDR/blob/soapy-rtlsdr-0.3.4/Settings.cpp#L400-L499)

## Receive FT8 and FT4 on the ThinkPad

Run the USB checks and TDIGI as the signed-in desktop user.

1. Install the Extra packages after a full upgrade:

	```sh
	sudo pacman -Syu --needed rtl-sdr soapysdr soapyrtlsdr
	```

	The design inspected Arch Extra's rtl-sdr 1:2.0.3-1, soapysdr 0.9.0-1 and soapyrtlsdr 0.3.4-2 on 4 December 2026. The Soapy RTL module is under `/usr/lib/SoapySDR/modules0.9/` and links the matching system libSoapySDR and librtlsdr. The [tagged Osmocom driver](https://github.com/osmocom/rtl-sdr/blob/v2.0.3/src/tuner_r82xx.c#L1138-L1145) recognizes Blog V4 and V4L. The AUR rtl-sdr-blog package provides and conflicts with rtl-sdr; do not install both.

2. Connect the passive antenna and dongle. Bias tee stays off. Inspect the USB node permissions and ACL. The packaged `10-rtl-sdr.rules` grants access to common Realtek USB IDs through the `rtlsdr` group and `uaccess` tag. The package creates the group through sysusers. If access fails, add yourself to the group, log out and back in, then reconnect the dongle. Arch uses `rtlsdr`, not the `plugdev` group used by some distributions; on those systems follow the installed udev rule instead of changing global USB permissions:

	```sh
	sudo usermod -aG rtlsdr "$USER"
	```

3. Confirm USB access and model identification using the checks above.

4. Run the following as your signed-in user. Stop rtl_test with Ctrl-C before probing the same device.

	```sh
	rtl_test -s 2048000
	SoapySDRUtil --info
	SoapySDRUtil --find="driver=rtlsdr"
	SoapySDRUtil --probe="driver=rtlsdr,serial=<actual>"
	```

	Replace `<actual>` with the discovered serial. Record the USB identity, driver, gain range, sample rates and RF ranges.

5. Check `timedatectl status` or your NTP client's sync status. The PC's UTC clock should be accurate to within one second for FT8 and FT4.

6. Launch `tdigi-desktop 2>&1 | tee tdigi-desktop.log`. Open Settings, choose SoapySDR, scan, and select the device matching your serial and RX channel 0. Select the live source and close Settings; click the **20 m** band chip, then Start receive. The preset requests 2,048,000 samples/s. Use automatic gain (or a supported manual gain in Settings). Check the 14,050,000 Hz center and +24,000 Hz slice offset, which place the primary USB dial at **14.074 MHz** (FT8). The same preset also decodes **14.080 MHz** (FT4, +30,000 Hz). The RTL driver handles V4 frequency translation. Leave the passive antenna unpowered.

7. Observe at least four complete 15-second UTC slots after the first partial slot. If reception is quiet, stop, try the 40 m chip (7,010,000 Hz center, **7.074 MHz** FT8 and **7.0475 MHz** FT4 dials, +64,000 and +37,500 Hz; CW USB dial **7.0293 MHz**, +19,300 Hz, for the **7.030 MHz** carrier), restart. Then try a manual gain in dB within the probed range. Record the requested and applied settings and whether decoded slots and messages increase. Overflow incidents, known dropped IQ samples, unknown-length gaps and dropped decoder slots measure different conditions.

8. Compare the same UTC slots with a public KiwiSDR or WebSDR tuned to the same dial, or use PSKReporter observations for that band and time. Include the comparison receiver's location. Propagation and reporting delays affect which callsigns appear.

If a system-installed module crashes during an all-device scan, try the RTL-only `--find` command above. When it finds the dongle, open **File / receive YAML** in Settings and load the [Soapy YAML example](../examples/m2-soapy.yaml) with your own serial. This path enumerates only the configured driver. Manual gain uses `gain: {manual_db: 19.7}`. For a networked rtl_tcp receiver, see the [M1 live receiver guide](M1.md#live-rtl-sdr-hardware-test-pending).

## Report results

- Arch version, kernel, TDIGI build SHA, package checksum and output of `pacman -Q rtl-sdr soapysdr soapyrtlsdr wsjtx`.
- Dongle identity, antenna, USB access or driver errors, and output from `SoapySDRUtil --info`, `--find`, `--probe` and `rtl_test`.
- UTC interval, clock synchronization, driver/serial, gain mode and dB, sample rate, center, offset and resulting dial. Include requested settings and receiver readbacks.
- Screenshot of the monitor, receiver status line (source, sample rate, center/dial, phase), all loss counters, decoded FT8/FT4 rows and the remote comparison. Attach the captured `tdigi-desktop.log`. The waterfall is relative dBFS, not calibrated RF power. Include DF, SNR and DT when available. If reception fails, include the exact error and the outcome of the file-replay test above.

The current monitor keeps up to 500 newest decoded rows, while the decode counter covers the entire session. The shared waterfall is an opt-in 2,048-bin FFT of raw IQ, with up to eight display updates per second. It freezes at stop/EOF and clears on a gap or receiver reconfiguration. Docks, theme/layout switching, zoom, logging, remote access, other decoders and per-mode waterfalls are deferred. The ten Region 3 band presets use the dials documented in [DECISIONS.md](DECISIONS.md#region-3-receive-presets); both FT8 and FT4 decode when defined for the band. 160 m has no FT4 preset; the other decoders remain inactive. 60 m is listen-only and is not a Singapore amateur transmit allocation.

## Portable AppImage replay

The `tdigi-appimage-x86_64` CI artifact is the portable file/rtl_tcp profile.
Verify the SHA256SUMS manifest and retrieve the matching corresponding-source
material from the same run. Restore execute permission after downloading if
necessary; launch the image normally or run it without FUSE:

```sh
chmod +x TDIGI*.AppImage
./TDIGI*.AppImage --appimage-extract-and-run
```

The image contains its own WS decoder, not the WS GUI. Native Arch packages
continue to use system `wsjtx` and are the profile for direct USB through
SoapySDR. The CI gate replays the synthesized IQ fixture in clean Ubuntu 24.04
and Arch containers without a system decoder, checks the effective bundled
path and verifies that a missing bundled decoder prevents replay. It captures
a screenshot from the actual packaged webview.
