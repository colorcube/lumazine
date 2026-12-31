#!/usr/bin/env bash
# Installs what building the packages needs on Debian / Ubuntu (as root): compiler, LittleCMS 2,
# packaging tools and, if cargo is missing, Rust via rustup (the distributions' compilers are
# older than rust-version in Cargo.toml). Used by scripts/build-packages-container.sh and the
# release workflow. Usage: scripts/install-build-deps.sh egui|kde
#   egui  for lumazine (Ubuntu 24.04+ / Debian 13+)
#   kde   for lumazine-kde, adds CMake, Qt 6 and KDE Frameworks 6 (Debian 13+ / Ubuntu 26.04+)
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
packages=(ca-certificates curl git file g++ pkg-config dpkg-dev liblcms2-dev libwayland-dev libxkbcommon-dev libgl-dev)
case "${1:-}" in
    egui) ;;
    kde)
        packages+=(cmake ninja-build qt6-base-dev libegl-dev libkf6xmlgui-dev libkf6configwidgets-dev
            libkf6colorscheme-dev libkf6coreaddons-dev libkf6i18n-dev libkf6widgetsaddons-dev) ;;
    *) echo "usage: $0 egui|kde" >&2; exit 2 ;;
esac
apt-get update -qq
apt-get install -y -qq --no-install-recommends "${packages[@]}" >/dev/null
if ! command -v cargo >/dev/null && [ ! -x "${HOME}/.cargo/bin/cargo" ]; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
        sh -s -- -y -q --profile minimal --default-toolchain stable
fi
