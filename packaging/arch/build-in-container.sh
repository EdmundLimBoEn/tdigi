#!/usr/bin/env bash
set -euo pipefail

# Repository and artifact directory are separate bind mounts. Only this disposable
# container runs pacman as root; all package recipes run as an ordinary user.
out=/out
work=/home/builder/work
pacman -Syu --needed --noconfirm \
    base-devel git rustup pkgconf gtk3 alsa-lib webkit2gtk-4.1 librsvg xdotool soapysdr soapyrtlsdr rtl-sdr \
    qt5-base qt5-declarative fftw hamlib boost-libs libgcc libgfortran libgomp \
    libstdc++ libusb portaudio qt5-multimedia qt5-serialport readline \
    asciidoc asciidoctor boost cmake gcc-fortran ninja qt5-tools \
    python python-pip python-numpy python-scipy xorg-server-xvfb xorg-xauth dbus imagemagick ttf-dejavu mesa

useradd -m -s /bin/bash builder
install -d -o builder -g builder "$work"
as_builder() {
    runuser -u builder -- env -u CARGO_TARGET_DIR HOME=/home/builder RUSTUP_TOOLCHAIN=1.100.1 "$@"
}
as_builder rustup toolchain install 1.100.1 --profile minimal
as_builder rustup default 1.100.1
rustup_version=$(as_builder rustc --version)

# Resolve the package names from the verified recipes, not an AUR helper or
# a cached binary built against a different rolling-release ABI.
build_aur() {
    local name=$1 revision=$2
    as_builder git clone "https://aur.archlinux.org/$name.git" "$work/$name"
    as_builder git -C "$work/$name" checkout --detach "$revision"
    [[ $(as_builder git -C "$work/$name" rev-parse HEAD) == "$revision" ]]
    (
        cd "$work/$name"
        local hold=() cache=
        if [[ $name == qt5-websockets ]]; then
            cache=${TDIGI_ARCH_QT_PACK:-}
            if [[ -f $cache && ! -L $cache && -s $cache ]]; then
                if as_builder bash /repo/packaging/arch/qt-source.sh restore < "$cache"; then
                    cache=
                else
                    echo 'Discarding invalid Qt source cache. Fetching from KDE.' >&2
                fi
            fi
            # A clean builder can lose the first clone to a temporary KDE error.
            # Only retry a missing checkout. A bad digest or build must fail.
            if [[ ! -d kde-qtwebsockets ]] && ! as_builder makepkg --verifysource --noconfirm; then
                [[ ! -e kde-qtwebsockets ]] || exit 1
                echo 'Qt source download failed. Retrying in 10 seconds.' >&2
                sleep 10
            fi
            # --holdver skips refresh but still clones a missing checkout
            # and checks the source archive against the AUR SHA-256.
            hold=(--holdver)
        fi
        as_builder env MAKEFLAGS=-j2 makepkg --cleanbuild --noconfirm "${hold[@]}"
        if [[ -n $cache ]]; then
            as_builder bash /repo/packaging/arch/qt-source.sh save > "$cache.tmp"
            mv -- "$cache.tmp" "$cache"
        fi
        mapfile -t packages < <(as_builder makepkg --packagelist)
        # Exclude debug subpackages; install the exact runtime package.
        local package
        for package in "${packages[@]}"; do
            [[ $package == *-debug-* ]] && continue
            pacman -U --noconfirm "$package"
        done
    )
}
build_aur qt5-websockets 5d1816fa8a45120e25d4f5b1e9a0b3b169c84c63
build_aur wsjtx 7626071f8d0749a9e129777aaa63e27d29f1b1a1

# Build from the exact source and recipe distributed together in the artifact.
install -d -o builder -g builder "$work/tdigi"
cp "$out/PKGBUILD" "$out/tdigi-0.1.0.tar.gz" "$work/tdigi/"
chown builder:builder "$work/tdigi/"*
(
    cd "$work/tdigi"
    as_builder env CARGO_BUILD_JOBS=2 makepkg --cleanbuild --noconfirm
    mapfile -t packages < <(as_builder makepkg --packagelist)
    for package in "${packages[@]}"; do
        [[ $package == *-debug-* ]] && continue
        pacman -Qlp "$package"
        pacman -U --noconfirm "$package"
        cp "$package" "$out/"
    done
)
pacman -Qk tdigi-desktop
test -s /usr/share/licenses/tdigi-desktop/RUST-NOTICES.html
cp /usr/share/licenses/tdigi-desktop/RUST-NOTICES.html "$out/"
command -v jt9
command -v ft8sim
soapy_info=$(SoapySDRUtil --info)
echo "$soapy_info"
grep -E 'Available factories.*[[:space:],]rtlsdr([,[:space:]]|$)' <<<"$soapy_info"
ldd /usr/bin/tdigi-desktop | tee "$out/ldd.txt"
if grep -q 'not found' "$out/ldd.txt"; then
    echo 'Missing shared library' >&2
    exit 1
fi
printf '%s\n' "${TDIGI_SOURCE_SHA:?missing source revision}" "$rustup_version" > "$out/build-manifest.txt"
printf '%s\n' 'qt5-websockets AUR pin: 5d1816fa8a45120e25d4f5b1e9a0b3b169c84c63' \
    'wsjtx AUR pin: 7626071f8d0749a9e129777aaa63e27d29f1b1a1' >> "$out/build-manifest.txt"
pacman -Q >> "$out/build-manifest.txt"
(
    cd "$work/tdigi/src/tdigi-0.1.0"
    as_builder env CARGO_BUILD_JOBS=2 cargo test --locked --release -p tdigi-core -p tdigi-cli --features soapy -- --nocapture
    trap 'if [[ -d "$work/smoke" ]]; then cp -r "$work/smoke" "$out/"; fi' EXIT
    as_builder bash scripts/smoke-ui.sh --app /usr/bin/tdigi-desktop --out "$work/smoke"
    as_builder bash scripts/verify-pskreporter.sh "$work/smoke/pskreporter" "$work/smoke"
)
python3 - "$work/smoke/idle.json" "$work/smoke/olivia8-replay.json" "$work/smoke/olivia16-replay.json" <<'PYTHON'
import json, sys

with open(sys.argv[1]) as report:
    sources = json.load(report)["state"]["enabledSourceTypes"]
if "soapy" not in sources:
    sys.exit(f"Installed tdigi-desktop is missing SoapySDR support: {sources}")
for path in sys.argv[2:]:
    with open(path) as report:
        data = json.load(report)
    if data["phase"] != "finished" or "".join(r["message"] for r in data["records"]) != "CQ TEST 73":
        sys.exit(f"Installed tdigi-desktop failed Olivia replay: {path}")
PYTHON
