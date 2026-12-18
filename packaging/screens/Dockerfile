# The window under a virtual screen, to be looked at without a desktop. See run.sh.
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends \
    build-essential pkg-config ca-certificates curl git \
    libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libfontconfig-dev libfreetype-dev \
    libssl-dev libvulkan-dev libx11-xcb-dev libxcb1-dev libasound2-dev \
    xvfb x11-utils imagemagick xterm xdotool ffmpeg mesa-vulkan-drivers fonts-dejavu fonts-liberation \
    openssh-server openssh-client iproute2 procps >/dev/null
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain beta
