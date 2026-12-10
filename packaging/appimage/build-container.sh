#!/usr/bin/env bash
set -euo pipefail
trap 'chown -R "$TDIGI_UID:$TDIGI_GID" /out /cache' EXIT
# Inputs are mounted read-only; all build products stay in a fresh scratch checkout.
mkdir -p /work/src
cd /work
tar xf /out/tdigi-source-snapshot.tar -C src
cd src
export XDG_CACHE_HOME=/work/cache
export CARGO_TARGET_DIR=/work/target
export RUSTUP_TOOLCHAIN=1.100.1 SOURCE_DATE_EPOCH
export APPIMAGE_EXTRACT_AND_RUN=1
export LC_ALL=C.UTF-8
mkdir -p /out/product /out/fixture /work/ws /work/cli /work/reference
python3 packaging/appimage/fetch-tools.py /cache/tools "$XDG_CACHE_HOME/tauri"
tar xf "$XDG_CACHE_HOME/tauri/tauri-cli.tgz" -C /work/cli
export PATH=/work/cli:$PATH
cargo tauri --version
source_archive=$(python3 packaging/ws/fetch.py --cache /cache/ws source)
python3 packaging/ws/prepare-source.py "$source_archive" /work/ws/source
cmake -S /work/ws/source -B /work/ws/build -G Ninja -DCMAKE_BUILD_TYPE=Release -DTDIGI_BUILD_SIMULATORS=ON
cmake --build /work/ws/build --parallel "$(nproc)"
ctest --test-dir /work/ws/build --output-on-failure
# The pinned simulator is fixture-only, not copied into the installable image.
reference=$(python3 packaging/ws/fetch.py --cache /cache/ws linux)
cp "$source_archive.receipt.json" "$reference.receipt.json" /out/product/
dpkg-deb -x "$reference" /work/reference
python3 packaging/ws/audit-binary.py --source "$source_archive" --binary /work/ws/build/jt9 --map /work/ws/build/jt9.map --reference /work/reference/usr/bin/jt9 | tee /out/product/decoder-audit.txt
python3 packaging/ws/compare.py --reference /work/reference/usr/bin/jt9 --candidate /work/ws/build/jt9 --simulator /work/reference/usr/bin/ft8sim --ft4sim /work/ws/build/ft4sim | tee /out/product/decoder-parity.txt
cp /work/ws/build/jt9.map /out/product/decoder-link.map
export TDIGI_FT8SIM=/work/reference/usr/bin/ft8sim
export TDIGI_JT9=/work/ws/build/jt9
env TDIGI_FIXTURE_DIR=/out/fixture/demo-iq cargo test --locked -p tdigi-cli --release --test replay replay_expected_messages -- --exact
mkdir -p /out/fixture/examples
python3 packaging/appimage/make-wav.py /work/reference/usr/bin/ft8sim /out/fixture/261204_120000.wav
sha256sum /work/reference/usr/bin/ft8sim > /out/fixture/simulator-sha256.txt
cp examples/m1-file.yaml /out/fixture/examples/
cp crates/tdigi-cli/tests/data/expected.tsv /out/fixture/
(cd /out/fixture && sha256sum demo-iq/sample.cf32 examples/m1-file.yaml expected.tsv 261204_120000.wav simulator-sha256.txt > SHA256SUMS)
unset TDIGI_FT8SIM TDIGI_JT9
bash packaging/generate-notices.sh appimage
export LDAI_RUNTIME_FILE=/out/runtime-x86_64
test -x "$LDAI_RUNTIME_FILE"
config=packaging/tauri-appimage.json
if [[ -n "${TDIGI_TESTER_VERSION:-}" ]]; then
    python3 packaging/tester-config.py "$config" "$TDIGI_TESTER_VERSION" /work/tester-appimage.json
    config=/work/tester-appimage.json
else
    config="../../$config"
fi
(cd crates/tdigi-app && cargo tauri build --ci --bundles appimage --config "$config" -- --locked)
appdir="$CARGO_TARGET_DIR/release/bundle/appimage/TDIGI.AppDir"
test -d "$appdir"
for name in WebKitNetworkProcess WebKitWebProcess libwebkit2gtkinjectedbundle.so libwebkit2gtk-4.1.so.0 libjavascriptcoregtk-4.1.so.0 libgtk-3.so.0; do
    test -n "$(find "$appdir" -name "$name" -print -quit)"
done
bash packaging/appimage/test-bwrap-wrapper.sh
bash packaging/appimage/install-gst-launcher.sh "$appdir"
python3 packaging/appimage/relocate-webkit.py "$appdir" > /out/product/webkit-relocation.txt
python3 packaging/appimage/stage-webkit-helpers.py "$appdir" > /out/product/webkit-helpers.txt
python3 packaging/appimage/complete-gui-closure.py "$appdir" > /out/product/gui-closure.txt
resource="$appdir/usr/lib/TDIGI"
python3 packaging/appimage/stage-decoder.py /work/ws/build/jt9 "$resource/decoders/ws"
mv "$resource/decoders/ws/origins.json" /work/ws/decoder-origins.json
test ! -e "$appdir/usr/bin/jt9"
# Keep corresponding source and notices outside the executable. The binary and
# the source packs are distributed together in the same downloadable artifact.
python3 packaging/reproducible_tar.py /out/product/ws-decoder-source.tar.gz /work/ws/source source
bash packaging/source-pack.sh /out/product/tdigi-source.tar.gz /out/tdigi-source-snapshot.tar linux
python3 packaging/appimage/inventory.py "$appdir" /work/ws/decoder-origins.json /out/product /work/ws/build
cp /out/product/THIRD-PARTY-NOTICES.md "$resource/"
cp /out/product/source-index.json "$resource/"
cp -a /out/product/licenses "$resource/"
cp packaging/generated/RUST-NOTICES.html /out/product/
python3 packaging/appimage/verify-appdir.py seal "$appdir" /out/product/source-index.json
# Pack the completed AppDir without another linuxdeploy scan of private libraries.
export ARCH=x86_64
export OUTPUT=/out/product/TDIGI-x86_64.AppImage
# SquashFS stores per-entry mtimes as well as its creation time.
find "$appdir" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
"$XDG_CACHE_HOME/tauri/linuxdeploy-plugin-appimage-x86_64/linuxdeploy-plugin-appimage.AppImage" --appimage-extract-and-run --appdir "$appdir"
chmod +x "$OUTPUT"
# Verify the ordinary launcher and notices in the final packed image.
mkdir -p /work/final-image
(cd /work/final-image && "$OUTPUT" --appimage-extract >/dev/null)
python3 packaging/appimage/verify-appdir.py verify /work/final-image/squashfs-root /out/product/source-index.json
{
    printf '%s\n' "$TDIGI_SOURCE_SHA" "$TDIGI_BUILDER_IMAGE"
    rustc --version
    cargo tauri --version
    gcc --version
    gfortran --version
    dpkg-query -W -f='${binary:Package}\t${Version}\t${source:Package}\t${source:Version}\n'
    printf '\nSizes (bytes):\n'
    du -sb "$appdir"
    du -sb "$resource/decoders/ws"
    du -sb /work/final-image/squashfs-root
    stat --printf='%s %n\n' "$OUTPUT" /out/product/*source.tar*
} > /out/product/build-manifest.txt
(cd /out/product && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS && sha256sum -c SHA256SUMS)
