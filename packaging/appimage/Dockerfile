FROM ubuntu:22.04@sha256:b8b6ee6aa931ecd9d0d952abc34dc0e5f7c6a30c6bb71b079fe399fde0329c02
ARG DEBIAN_FRONTEND=noninteractive
RUN printf "%s\n" "deb http://archive.ubuntu.com/ubuntu jammy main" > /etc/apt/sources.list \
 && apt-get -o Acquire::Retries=3 -o APT::Update::Error-Mode=any update \
 && apt-get install -y --no-install-recommends ca-certificates=20211016
# Signed archive metadata fixes the versions of the binary and source packages.
RUN printf '%s\n' \
    'deb [check-valid-until=no] https://snapshot.ubuntu.com/ubuntu/20261130T000000Z/ jammy main universe' \
    'deb [check-valid-until=no] https://snapshot.ubuntu.com/ubuntu/20261130T000000Z/ jammy-updates main universe' \
    'deb [check-valid-until=no] https://snapshot.ubuntu.com/ubuntu/20261130T000000Z/ jammy-security main universe' \
    'deb-src [check-valid-until=no] https://snapshot.ubuntu.com/ubuntu/20261130T000000Z/ jammy main universe' \
    'deb-src [check-valid-until=no] https://snapshot.ubuntu.com/ubuntu/20261130T000000Z/ jammy-updates main universe' \
    'deb-src [check-valid-until=no] https://snapshot.ubuntu.com/ubuntu/20261130T000000Z/ jammy-security main universe' > /etc/apt/sources.list \
 && apt-get -o Acquire::Retries=10 -o Acquire::https::Timeout=60 -o APT::Update::Error-Mode=any update \
 && apt-get -o Acquire::Retries=10 -o Acquire::https::Timeout=60 install -y --no-install-recommends build-essential gfortran cmake ninja-build pkg-config libboost-dev libfftw3-dev \
      ca-certificates curl wget file python3 git xz-utils libqt5core5a desktop-file-utils patchelf librsvg2-bin \
      libgtk-3-dev libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libdbus-1-dev libayatana-appindicator3-dev librsvg2-dev \
      libgdk-pixbuf2.0-bin libglib2.0-dev-bin libglib2.0-bin gtk-update-icon-cache shared-mime-info \
      squashfs-tools gnupg \
 && apt-get clean
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -fL --retry 3 https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.100.1 \
 && cargo install cargo-about --version 0.9.3 --locked --features cli
WORKDIR /repo
