#!/usr/bin/env bash
set -euo pipefail
# Build against the exact upstream release; the source tree is an explicit input.
src=$(realpath "${1:?JS8Call v2.2.0-ga source tree required}")
out=${2:-tdigi-js8-text}
here=$(dirname "$(realpath "$0")")
test "$(git -C "$src" rev-parse HEAD)" = 99018054a3b273f7086f4e086f5b848c645c23c8
c++ -O0 -std=c++14 -Dfortran_charlen_t=size_t -fPIC -ffunction-sections -fdata-sections -Wl,--gc-sections \
    $(pkg-config --cflags Qt5Core) -I"$src" "$here/main.cpp" \
    "$src"/{decodedtext,varicode,jsc,jsc_map,jsc_list}.cpp \
    $(pkg-config --libs Qt5Core) -o "$out"
# An optional third path builds the independent offline frame fixture, never shipped.
if [[ $# -ge 3 ]]; then
    c++ -O0 -std=c++14 -Dfortran_charlen_t=size_t -fPIC -ffunction-sections -fdata-sections -Wl,--gc-sections \
        $(pkg-config --cflags Qt5Core) -I"$src" "$here/fixture.cpp" \
        "$src"/{varicode,jsc,jsc_map,jsc_list}.cpp \
        $(pkg-config --libs Qt5Core) -o "$3"
fi
