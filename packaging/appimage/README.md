# Portable Linux packaging

Run from a clean committed checkout:

```sh
bash packaging/appimage/build.sh dist/appimage-build
bash packaging/appimage/smoke.sh ubuntu:24.04 dist/appimage-build dist/smoke/ubuntu
bash packaging/appimage/smoke.sh archlinux:latest dist/appimage-build dist/smoke/arch
```

The portable build uses the digest-pinned Jammy base in `Dockerfile`.
There is no system jt9 or GUI library inside either test image; only display,
screenshot and sandbox helpers are installed. The Tauri AppImage AppDir is
assembled first; then the private WS decoder ELF closure is inserted and the
output-only plugin creates the final image. WebKit helper relocation preserves
host sandbox bind paths; bubblewrap and the DBus proxy are bundled. The host
ABI remains glibc, GL/Mesa, X11/Wayland, fontconfig/freetype and the GUI compiler
runtime (the decoder retains its separate runtime). A clean nonroot replay checks DOM
rows, exact decoder path, library origins and a missing-decoder mutation.

## Jammy input lock

Ubuntu snapshot index requests repeatedly returned HTTP 500/503 during the
initial CI runs. The builder therefore uses a stronger content lock:
`ubuntu-packages.lock.json` contains the full resolved package set, each
new/upgraded .deb's pool path, byte count, SHA256, source identity, exact
installed version set and authenticated InRelease index digests.
`ubuntu-sources.lock.json` contains the exact source package files from the same
signed source indexes. Both locks were generated using apt's dependency solver
and authenticated Jammy archive metadata on the exact base image.

Ordinary Ubuntu archive/security URLs and the dated snapshot pool are only
byte mirrors. Downloads from either are accepted only if they match the lock;
an unavailable historical version fails the build, rather than selecting a new
version. The Dockerfile re-verifies every .deb, installs the entire locked
closure with networking disabled and compares the installed version set.
The source inventory downloads only the locked source versions actually
corresponding to files in the AppDir or compiled into the private decoder,
including Boost CRC headers and actually linked static archives, not all 279
builder source packages. The Linux Rust source pack retains source for the
Linux target and resolution stubs for other platforms, not Windows SDK
binaries. It includes the generated Rust notice required by the application
resource configuration. CI rebuilds the application from this archive with no network or
registry cache, and compares two clean final AppImage builds by SHA-256.
The run-specific link is delivered next to the image in ci-run.txt; installed
notices and the source index identify the immutable source revision.

To refresh intentionally, start a disposable container from the exact Jammy
base image, configure jammy, jammy-updates and jammy-security with both deb
and deb-src indexes, run authenticated `apt-get update`, and run
`python3 packaging/appimage/lock-ubuntu.py <container-name>`. Review the
resulting lock diff and run both replay gates. Do not regenerate these locks
during package CI, and update the snapshot fallback timestamp only when
refreshing a snapshot.

The source-built type-2 AppImage runtime has its own digest-pinned Alpine
builder and package/source receipt. See `runtime-relink.md` for LGPL relinking.

## WebKit sandbox on Linux

The packaged AppRun hook enables WebKitGTK's bubblewrap sandbox on every
ordinary launch; CI does not inject a sandbox override. The desktop process
and private decoder run as the desktop user, outside the WebKit web-process
sandbox. Both clean-container tests require the actual WebKitWebProcess to
have a nested PID namespace, not merely a running bubblewrap helper.

Ubuntu 24.04 enables AppArmor's restriction on unprivileged user namespaces.
On hosts where this prevents WebKit from launching (e.g. bubblewrap reports
`setting up uid map: Permission denied`), ask the administrator to install a
path-specific AppArmor profile for the trusted AppImage at its permanent
installation path, such as `/opt/tdigi/TDIGI.AppImage`:

```apparmor
abi <abi/4.0>,
include <tunables/global>

profile tdigi /opt/tdigi/TDIGI.AppImage flags=(unconfined) {
  userns,
}
```

The profile may be loaded with `sudo apparmor_parser -r /etc/apparmor.d/tdigi`.
Adjust the attachment path for the actual installed image. This grants the
trusted launcher access to user namespaces without changing the host-wide
restriction; the profile itself is not a desktop-process confinement policy.
For extraction-based installations use the permanent desktop executable
path as the attachment. If the host administrator does not permit user
namespaces, use the native distro package instead; the AppImage does not
silently disable the WebKit sandbox. The clean container tests grant nested
user namespaces only within the disposable test container.
