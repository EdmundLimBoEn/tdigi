#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
source_dir="$work/ws"
archive=$(python3 packaging/ws/fetch.py --cache "$work/cache" source)
python3 packaging/ws/prepare-source.py "$archive" "$source_dir"
export FC="$(brew --prefix gcc)/bin/gfortran"
if [[ ! -x "$FC" ]]; then
  compilers=("$(brew --prefix gcc)"/bin/gfortran-*)
  export FC="${compilers[0]}"
fi
cmake -S "$source_dir" -B "$work/build" -G Ninja -DCMAKE_BUILD_TYPE=Release -DTDIGI_BUILD_SIMULATORS=ON \
  -DCMAKE_PREFIX_PATH="$(brew --prefix fftw);$(brew --prefix boost)"
cmake --build "$work/build" --parallel 3
ctest --test-dir "$work/build" --output-on-failure

dest="$PWD/packaging/generated/macos/decoders/ws"
mkdir -p "$dest"
cp "$work/build/ft8sim" packaging/generated/macos/
cp "$work/build/jt9" "$source_dir"/{COPYING,COPYING.outer,AUTHORS,README.md} "$dest/"
dylibbundler -od -b -x "$dest/jt9" -d "$dest/lib" -p @executable_path/lib/ \
  -s "$(dirname "$("$FC" -print-file-name=libgfortran.dylib)")" -s "$(brew --prefix fftw)/lib"
for binary in "$dest"/lib/*.dylib "$dest/jt9"; do
  codesign --force --sign - "$binary"
done
mkdir -p dist/macos
tar -czf dist/macos/ws-source.tar.gz -C "$work" ws
brew info --json=v2 fftw gcc > dist/macos/dependencies.json
