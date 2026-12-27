# SoapySDR on macOS

TDIGI's macOS app (Apple Silicon) talks to local receivers (RTL-SDR, Airspy, HackRF and others) through SoapySDR. SoapySDR is not bundled. Install it with Homebrew:

```sh
brew install soapysdr soapyrtlsdr
```

Add the module for your receiver instead of, or as well as, `soapyrtlsdr`. Then open TDIGI, choose SoapySDR in Settings and scan.

## If scanning fails

Run the hidden diagnostics flag from Terminal and send its output with any bug report:

```sh
/Applications/TDIGI.app/Contents/MacOS/tdigi-desktop --soapy-diagnostics
```

It prints the SoapySDR library version, the plugin folders it searches, whether each plugin loaded (with the loader's error if not) and the receivers it can see. It exits 0 when the library loaded and every plugin was accepted.

## How it fits together

- **Weak link.** The app links Homebrew's `libSoapySDR` weakly (`crates/tdigi-app/build.rs`). Without Homebrew SoapySDR the app still opens; scanning explains what to install instead of the app failing to launch.
- **One library copy.** Plugins link to Homebrew's `libSoapySDR`. TDIGI must use that same copy, because a second copy keeps its own device registry and would never see the plugins' devices. That is why the library is not bundled and why plugins from another prefix (for example MacPorts) are not added to the search path.
- **Library validation.** The app is ad hoc signed with Hardened Runtime. Hardened Runtime normally refuses code that was not signed by the same team, which includes every Homebrew plugin. `Entitlements.plist` therefore carries `com.apple.security.cs.disable-library-validation`.
- **Launched from Finder.** Finder gives apps no shell environment, so `SOAPY_SDR_PLUGIN_PATH` from your shell profile is not seen. Homebrew's SoapySDR is built with the Homebrew prefix as its root, so its default plugin folder (`/opt/homebrew/lib/SoapySDR/modules<ABI>`) works without it.

## CI checks

`.github/workflows/macos.yml` builds the app with the `soapy` feature on an Apple Silicon runner, then checks the packaged, signed app: libSoapySDR is weakly linked; the signed entitlements include library validation off; `--soapy-diagnostics` loads a test plugin and Homebrew's RTL-SDR plugin under Hardened Runtime; and with libSoapySDR moved away the app still starts and prints the install hint. With the same library missing, the desktop test binary also checks startup detection, saved receiver lookup, manual scanning, cancellation and the explanation for an empty scan.

Not covered by CI: a real receiver, USB access from the signed app, and Intel Macs (TDIGI's macOS build is Apple Silicon only).
