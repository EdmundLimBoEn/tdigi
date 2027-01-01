#!/usr/bin/env bash
set -euo pipefail
src=$(realpath "${1:?JS8Call v2.2.0-ga source tree required}")
out=$(realpath -m "${2:-tdigi-js8-encode}")
here=$(dirname "$(realpath "$0")")
test "$(git -C "$src" rev-parse HEAD)" = 99018054a3b273f7086f4e086f5b848c645c23c8
build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT
cd "$build"
gfortran -std=legacy -ffunction-sections -c "$src"/lib/{crc,packjt,ft8/encode174,js8/genjs8}.f90
c++ -O0 -std=c++14 -Dfortran_charlen_t=size_t -fPIC -ffunction-sections -fdata-sections -Wl,--gc-sections \
    $(pkg-config --cflags Qt5Core) -I"$src" "$here/encode.cpp" \
    "$src"/{varicode,jsc,jsc_map,jsc_list,lib/crc12}.cpp ./*.o \
    $(pkg-config --libs Qt5Core) "$(gfortran -print-file-name=libgfortran.so)" -o "$out"
