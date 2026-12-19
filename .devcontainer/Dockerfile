FROM mcr.microsoft.com/devcontainers/base:ubuntu-24.04

RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        build-essential pkg-config git curl ca-certificates \
        python3 python3-venv python3-pip \
        libasound2-dev libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev \
        libxrandr-dev libgl1-mesa-dev libfontconfig1-dev libsoapysdr-dev \
        mingw-w64 \
    && rm -rf /var/lib/apt/lists/*

USER vscode
ENV PATH="/home/vscode/.cargo/bin:${PATH}"
COPY rust-toolchain.toml /tmp/rust-toolchain.toml
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none --profile minimal \
    && TC="$(sed -n 's/^channel *= *"\(.*\)"/\1/p' /tmp/rust-toolchain.toml)" \
    && rustup toolchain install "$TC" --profile minimal \
         -c rustfmt -c clippy -c llvm-tools-preview -t x86_64-pc-windows-gnu \
    && rustup default "$TC"
