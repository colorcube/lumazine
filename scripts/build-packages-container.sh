#!/usr/bin/env bash
# Builds the release packages in containers (podman or docker), like the release workflow does:
# lumazine (egui) on Ubuntu 24.04, lumazine-kde on Debian 13. Packages land in dist/.
# Usage: scripts/build-packages-container.sh [egui] [kde] [VAR=value ...]
#   e.g. scripts/build-packages-container.sh kde LUMAZINE_MAINTAINER="Name <address>"
# With bin/use-local-lumaprint active, the local LumaPrint checkout is mounted and used.
set -euo pipefail
PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENGINE="${ENGINE:-$(command -v podman || command -v docker)}"
flavours=()
env_args=()
for arg in "$@"; do
    case "${arg}" in
        egui | kde) flavours+=("${arg}") ;;
        *=*) env_args+=(-e "${arg}") ;;
        *) echo "unknown argument: ${arg}" >&2; exit 2 ;;
    esac
done
((${#flavours[@]})) || flavours=(egui kde)
mounts=(-v "${PROJECT_DIR}:/src:Z")
local_lumaprint="$(sed -n 's/^lumaprint-ui-kit = { path = "\(.*\)\/crates\/ui-kit" }/\1/p' "${PROJECT_DIR}/.cargo/config.toml" 2>/dev/null || true)"
[[ -n "${local_lumaprint}" ]] && mounts+=(-v "${local_lumaprint}:${local_lumaprint}:ro,Z")
for flavour in "${flavours[@]}"; do
    case "${flavour}" in
        egui) image=docker.io/library/ubuntu:24.04 ;;
        kde) image=docker.io/library/debian:13 ;;
    esac
    # Cargo's download cache survives between runs in named volumes; the build directory is
    # per image, apart from the host's target/.
    "${ENGINE}" run --rm "${mounts[@]}" \
        -v lumazine-cargo-registry:/root/.cargo/registry -v lumazine-cargo-git:/root/.cargo/git \
        -w /src -e "BUILD_DIR=/src/target/pkg-${flavour}" -e DIST_DIR=/src/dist "${env_args[@]}" \
        "${image}" bash -c "scripts/install-build-deps.sh ${flavour} && scripts/build-packages.sh ${flavour}"
done
