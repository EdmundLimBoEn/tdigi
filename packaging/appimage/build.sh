#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
out="$(realpath -m "${1:-dist/appimage-build}")"
cache="$(realpath -m "${TDIGI_APPIMAGE_CACHE:-$HOME/.cache/tdigi-appimage}")"
mkdir -p "$out" "$cache"
image=tdigi-appimage-jammy:build
git archive --format=tar HEAD > "$out/tdigi-source-snapshot.tar"
bash packaging/appimage/runtime.sh "$out"
docker build -t "$image" -f packaging/appimage/Dockerfile packaging/appimage
docker image inspect "$image" --format '{{.Id}}' > "$out/builder-image.txt"
docker run --rm \
    -e TDIGI_SOURCE_SHA="$(git rev-parse HEAD)" -e SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)" \
    -e TDIGI_BUILDER_IMAGE="$(cat "$out/builder-image.txt")" -e GITHUB_TOKEN \
    --mount "type=bind,src=$root,dst=/input,readonly" \
    --mount "type=bind,src=$out,dst=/out" \
    --mount "type=bind,src=$cache,dst=/cache" \
    "$image" bash /input/packaging/appimage/build-container.sh

docker run --rm --network none --mount "type=bind,src=$out/product,dst=/source,readonly" \
    "$image" bash -euc 'mkdir -p /work/ws && tar xf /source/ws-decoder-source.tar.gz -C /work/ws
      cmake -S /work/ws/source -B /work/ws/build -G Ninja -DCMAKE_BUILD_TYPE=Release -DTDIGI_BUILD_SIMULATORS=ON
      cmake --build /work/ws/build --parallel "$(nproc)"
      ctest --test-dir /work/ws/build --output-on-failure'
