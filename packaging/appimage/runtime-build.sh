#!/usr/bin/env bash
# Build rather than ship the stock type-2 runtime: its static-library provenance
# cannot be established solely from the appimagetool binary release.
set -euo pipefail
if [[ -n "${TDIGI_UID:-}" ]]; then
  trap 'chown -R "$TDIGI_UID:$TDIGI_GID" /out' EXIT
fi
scripts=/repo/packaging/appimage
mkdir -p /out/product /out/runtime-licenses /work
cd /work
mkdir -p source
cp "$scripts"/runtime-packages.lock "$scripts"/runtime-build.sh "$scripts"/runtime-package-sources.py "$scripts"/runtime-relink.md "$scripts"/../reproducible_tar.py source/
download() {
  curl -fL --retry 3 --max-time 600 -o "$2" "$1"
  printf '%s  %s\n' "$3" "$2" | sha256sum -c -
}
download https://codeload.github.com/AppImage/type2-runtime/tar.gz/fedfad51acc2860b2916a1eef32ba4a500ff31ef source/runtime.tar.gz e27ea3c837e9c660e1a9a2993b673ae93bbb53077330efba8654031e302d4e8e
download https://github.com/libfuse/libfuse/releases/download/fuse-3.15.0/fuse-3.15.0.tar.xz source/fuse-3.15.0.tar.xz 70589cfd5e1cff7ccd6ac91c86c01be340b227285c5e200baa284e401eea2ca0
download https://github.com/vasi/squashfuse/archive/0.5.2.tar.gz source/squashfuse-0.5.2.tar.gz db0238c5981dabbd80ee09ae15387f390091668ca060a7bc38047912491443d3
tar xf source/runtime.tar.gz
mv type2-runtime-* runtime
tar xf source/fuse-3.15.0.tar.xz
(
  cd fuse-3.15.0
  patch -p1 < /work/runtime/patches/libfuse/mount.c.diff
  CFLAGS="-ffile-prefix-map=/work=." meson setup --prefix=/usr --default-library=static build
  ninja -C build install
)
tar xf source/squashfuse-0.5.2.tar.gz
(
  cd squashfuse-0.5.2
  ./autogen.sh
  CFLAGS="-ffunction-sections -fdata-sections -Os -ffile-prefix-map=/work=." ./configure LDFLAGS="-static"
  make -j"$(nproc)"
  make install
  install -c -m 644 ./*.h /usr/local/include/squashfuse/
)
cd runtime/src/runtime
printf 'https://github.com/AppImage/type2-runtime/commit/fedfad5\n' > version
# The stock Makefile uses mimalloc as a malloc interposer. The receive-only
# runtime needs no such interposer; use musl's own allocator instead.
# Keep a separate relocatable object so recipients can relink a replaced libfuse.
gcc -std=gnu99 -Os -D_FILE_OFFSET_BITS=64 -DGIT_COMMIT=\"https://github.com/AppImage/type2-runtime/commit/fedfad5\" \
  -ffunction-sections -fdata-sections -I/usr/local/include/squashfuse -I/usr/include/fuse3 -c runtime.c -o runtime.o
gcc -static-pie -Wl,--gc-sections -T data_sections.ld runtime.o \
  -lsquashfuse -lsquashfuse_ll -lzstd -lz -lfuse3 -Wl,-Map,/out/product/runtime.map -o runtime
# Fail closed if the actual linked static archive closure changes.
archives=$(grep -Eo '/[^ (]+\.a' /out/product/runtime.map | sed 's@.*/@@' | sort -u)
expected=$'libc.a\nlibfuse3.a\nlibgcc.a\nlibgcc_eh.a\nlibsquashfuse.a\nlibsquashfuse_ll.a\nlibssp_nonshared.a\nlibz.a\nlibzstd.a'
test "$archives" = "$expected"
printf '%s\n' "$archives" > /work/source/runtime-linked-archives.txt
strip --strip-debug --strip-unneeded runtime
printf 'AI\002' | dd of=runtime bs=1 count=3 seek=8 conv=notrunc
cp runtime /out/runtime-x86_64
cp runtime.o data_sections.ld /work/source/
cp /work/fuse-3.15.0/LGPL2.txt /out/runtime-licenses/libfuse-LGPL2.txt
cp /work/squashfuse-0.5.2/LICENSE /out/runtime-licenses/squashfuse-LICENSE
cp /work/runtime/LICENSE /out/runtime-licenses/type2-runtime-LICENSE
cd /work
apk info -vv | LC_ALL=C sort > source/alpine-packages.txt
python3 "$scripts/runtime-package-sources.py" source/alpine-source
# Source licence files from the matched static library tarballs.
for spec in 'musl COPYRIGHT' 'zlib LICENSE' 'zstd LICENSE' 'gcc COPYING.RUNTIME'; do
    set -- $spec
    for archive in source/alpine-source/"$1"/distfiles/*; do
        if tar tf "$archive" > /tmp/runtime-tarlist 2>/dev/null; then
            match=$(grep -E "^[^/]+/$2$" /tmp/runtime-tarlist | head -1 || true)
            if [[ -n "$match" ]]; then
                tar -xOf "$archive" "$match" > "/out/runtime-licenses/$1-$2"
                break
            fi
        fi
    done
    test -s "/out/runtime-licenses/$1-$2"
done
python3 "$scripts/../reproducible_tar.py" /out/product/appimage-runtime-source.tar.gz source source
/out/runtime-x86_64 --appimage-version
