# What a release is built in. Debian 13 is the oldest system a release runs
# on: what is built here also runs on newer distributions (Ubuntu 25.04,
# Fedora 42, Arch).
FROM debian:trixie
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential ca-certificates curl git pkg-config clang meson ninja-build nasm hwdata \
    libseat-dev libinput-dev libudev-dev libgbm-dev libdrm-dev libegl-dev libwayland-dev \
    libxkbcommon-dev libpam0g-dev libfontconfig-dev libfreetype-dev libasound2-dev \
    libpipewire-0.3-dev libglib2.0-dev
# libdisplay-info changes its name (.so.2, .so.3) between distributions, so it
# goes inside the program.
RUN git clone -q --depth 1 --branch 0.2.0 https://gitlab.freedesktop.org/emersion/libdisplay-info.git /tmp/di \
    && meson setup /tmp/di/build /tmp/di --buildtype=release --default-library=static --libdir=lib \
    && meson install -C /tmp/di/build && rm -rf /tmp/di
ENV LIBDISPLAY_INFO_STATIC=1 RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/usr/local/bin:/usr/bin:/bin
# The version rust-toolchain.toml names.
ARG RUST
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y -q --profile minimal --default-toolchain "$RUST" --no-modify-path
