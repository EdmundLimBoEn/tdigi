FROM ubuntu:22.04@sha256:b8b6ee6aa931ecd9d0d952abc34dc0e5f7c6a30c6bb71b079fe399fde0329c02
ARG DEBIAN_FRONTEND=noninteractive
# Every .deb has already been verified against the content lock generated from
# Ubuntu's signed archive metadata. A mutable apt index is never used at build
# time: ordinary archives and the snapshot service are only mirrors for bytes.
COPY debs/ /locked-debs/
COPY installed.txt /locked-installed.txt
COPY debs.sha256 /locked-debs.sha256
RUN --network=none (cd /locked-debs && sha256sum -c /locked-debs.sha256) \
 && apt-get install --yes --no-install-recommends /locked-debs/*.deb \
 && dpkg-query -W -f='${Package}\t${Architecture}\t${Version}\n' | LC_ALL=C sort > /actual-installed.txt \
 && diff -u /locked-installed.txt /actual-installed.txt \
 && rm -rf /locked-debs
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -fL --retry 3 https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.100.1 \
 && cargo install cargo-about --version 0.9.3 --locked --features cli \
 && cargo install cargo-vendor-filterer --version 0.5.18 --locked
WORKDIR /repo
