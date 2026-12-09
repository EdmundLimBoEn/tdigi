# Rebuilding or relinking the AppImage runtime

`appimage-runtime-source.tar.gz` contains the pinned type-2 runtime source
(commit fedfad51acc2860b2916a1eef32ba4a500ff31ef), its libfuse 3.15.0 patch,
the unmodified libfuse and squashfuse 0.5.2 archives, and the matched Alpine
source archives and package recipes for the statically linked musl, zlib,
zstd and GCC support code. `runtime-linked-archives.txt` records the audited static archive closure.
The full `runtime.map` is delivered alongside the image and source archive,
not within the archive: GCC LTO creates temporary filenames in it.

Use the Alpine 3.21 builder digest
`sha256:bc21487101ae47172509130ee1092cc273a831968d64b617776d1f69c81e42ab`
with the package versions in `runtime-packages.lock` and
`alpine-packages.txt`. The included `runtime-build.sh` shows the exact
compile and link sequence, including the libfuse patch and source versions;
its downloads are the archives already supplied in this source pack.

To relink against a modified LGPL libfuse, rebuild it (and squashfuse if
needed) from the supplied sources with the same static build options. Keep
the compatible interface and set a replacement library search directory
before the system archives:

```sh
gcc -static-pie -Wl,--gc-sections -T data_sections.ld runtime.o \
    -L/path/to/replacement-libfuse \
    -lsquashfuse -lsquashfuse_ll -lzstd -lz -lfuse3 -o runtime
strip --strip-debug --strip-unneeded runtime
printf 'AI\002' | dd of=runtime bs=1 count=3 seek=8 conv=notrunc
```

The bundled runtime prefix is not a signature or integrity restriction.
Extract the AppImage with `--appimage-extract`, then pack that AppDir
with the output plugin identified in `packaging/appimage/tools.lock.json`,
setting `LDAI_RUNTIME_FILE` to the replacement runtime. The supplied
`packaging/appimage/build-container.sh` demonstrates this invocation.
