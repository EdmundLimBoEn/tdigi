#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
bash packaging/appimage/test-apprun-gst.sh
out="$(realpath -m "${1:-dist/appimage-build}")"
cache="$(realpath -m "${TDIGI_APPIMAGE_CACHE:-$HOME/.cache/tdigi-appimage}")"
mkdir -p "$out" "$cache"
image=tdigi-appimage-jammy:build
source_sha="$(git rev-parse HEAD)"
source_epoch="$(git log -1 --format=%ct "$source_sha")"
export SOURCE_DATE_EPOCH="$source_epoch"
git archive --format=tar "$source_sha" > "$out/tdigi-source-snapshot.tar"
bash packaging/appimage/runtime.sh "$out"
context="$(mktemp -d)"
trap 'rm -rf "$context"' EXIT
cp packaging/appimage/Dockerfile "$context/"
python3 packaging/appimage/ubuntu_inputs.py "$cache/ubuntu-binaries" "$context"
docker build -t "$image" "$context"
docker image inspect "$image" --format '{{.Id}}' > "$out/builder-image.txt"
docker run --rm \
    -e TDIGI_UID="$(id -u)" -e TDIGI_GID="$(id -g)" \
    -e TDIGI_SOURCE_SHA="$source_sha" -e SOURCE_DATE_EPOCH="$source_epoch" \
    -e TDIGI_BUILDER_IMAGE="$(cat "$out/builder-image.txt")" -e GITHUB_TOKEN \
    -e TDIGI_TESTER_VERSION \
    -e GITHUB_SERVER_URL -e GITHUB_REPOSITORY -e GITHUB_RUN_ID \
    --mount "type=bind,src=$root,dst=/input,readonly" \
    --mount "type=bind,src=$out,dst=/out" \
    --mount "type=bind,src=$cache,dst=/cache" \
    "$image" bash /input/packaging/appimage/build-container.sh

docker run --rm --network none -e SOURCE_DATE_EPOCH="$source_epoch" -e LC_ALL=C.UTF-8 --mount "type=bind,src=$out/product,dst=/source,readonly" \
    "$image" bash -euc 'mkdir -p /work/ws && tar xf /source/ws-decoder-source.tar.gz -C /work/ws
      cmake -S /work/ws/source -B /work/ws/build -G Ninja -DCMAKE_BUILD_TYPE=Release -DTDIGI_BUILD_SIMULATORS=ON
      cmake --build /work/ws/build --parallel "$(nproc)"
      ctest --test-dir /work/ws/build --output-on-failure
      expected=$(awk "/^jt9 SHA-256 /{print \$3}" /source/decoder-audit.txt)
      actual=$(sha256sum /work/ws/build/jt9 | cut -d" " -f1)
      test "$expected" = "$actual"
      echo "Network-disabled WS rebuild matched original decoder SHA-256 $actual"
      mkdir -p /work/app /work/cargo-home
      tar xf /source/tdigi-source.tar.gz -C /work/app
      cd /work/app/tdigi
      test -z "$(find vendor -type f \( -iname "WebView2Loader*.dll" -o -iname "WebView2Loader*.lib" -o -iname "WebView2Loader*.a" \) -print -quit)"
      test -s packaging/generated/RUST-NOTICES.html
      export CARGO_HOME=/work/cargo-home CARGO_TARGET_DIR=/work/app-target RUSTUP_TOOLCHAIN=1.100.1
      cargo build --locked --offline --release -p tdigi-app --features custom-protocol
      test -x /work/app-target/release/tdigi-desktop
      echo "Network-disabled TDIGI build succeeded from Linux target-filtered source pack"' | tee "$out/product/offline-rebuild.txt"
(cd "$out/product" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS && sha256sum -c SHA256SUMS)
