#!/usr/bin/env bash
# Builds the release packages into dist/ (as kniff and LumaView do). Usage:
#   scripts/build-packages.sh egui   lumazine (egui) .deb, .rpm and .tar.gz
#   scripts/build-packages.sh kde    lumazine-kde (Qt 6 / KDE Frameworks 6) .deb and .rpm
#
# Build each on the oldest system it is meant for: egui on Ubuntu 24.04 (glibc 2.39), kde on
# Debian 13 (the oldest with KDE Frameworks 6: glibc 2.41, Qt 6.8, KF 6.13; see
# scripts/build-packages-container.sh). The packages then run on newer Debian and Ubuntu, Fedora
# and openSUSE as well. Dependencies are worked out from the binaries:
#   .rpm  the linked libraries by soname, with the symbol versions the binary needs (such as
#         libQt6Core.so.6(Qt_6.8)(64bit)), so one file fits every RPM distribution and rpm refuses
#         a system whose Qt or glibc is too old;
#   .deb  the Debian package names with minimum versions from dpkg-shlibdeps.
# Libraries the egui app only opens at run time (OpenGL, Wayland, xkbcommon) are added by hand.
# Packages are made with nfpm, which is downloaded if missing.
#
#   LUMAZINE_MAINTAINER   "Name <address>" for the package metadata (default: colorcube)
#   BUILD_DIR, DIST_DIR   where to build and where the packages go
set -euo pipefail
PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUILD_DIR="${BUILD_DIR:-${PROJECT_DIR}/target/pkg}"
DIST_DIR="${DIST_DIR:-${PROJECT_DIR}/dist}"
MAINTAINER="${LUMAZINE_MAINTAINER:-colorcube}"
NFPM_VERSION=2.48.0
declare -A NFPM_SHA256=(
    [x86_64]=6d7f9a28b2f397934403950fcbba83f598b08d02edbe79a0815b3b4897341750
    [arm64]=a9a75213763783b7669719e505474c748c5ad7dc66591a195619deb50f85c2f4
)
export PATH="${HOME}/.cargo/bin:${PATH}"

FLAVOUR="${1:-}"
case "${FLAVOUR}" in
    egui) NAME=lumazine ;;
    kde) NAME=lumazine-kde ;;
    *) echo "usage: $0 egui|kde" >&2; exit 2 ;;
esac

VERSION="$(sed -n 's/^version = "\([0-9.]*\)"/\1/p' "${PROJECT_DIR}/Cargo.toml" | head -n1)"
case "$(uname -m)" in
    x86_64) ARCH=amd64 NFPM_ARCH=x86_64 ;;
    aarch64) ARCH=arm64 NFPM_ARCH=arm64 ;;
    *) echo "unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac

nfpm_bin() {
    if command -v nfpm >/dev/null; then
        command -v nfpm
        return
    fi
    local dir="${BUILD_DIR}/nfpm-${NFPM_VERSION}"
    if [[ ! -x "${dir}/nfpm" ]]; then
        local tgz="nfpm_${NFPM_VERSION}_Linux_${NFPM_ARCH}.tar.gz"
        mkdir -p "${dir}"
        curl -fsSL -o "${dir}/${tgz}" "https://github.com/goreleaser/nfpm/releases/download/v${NFPM_VERSION}/${tgz}"
        echo "${NFPM_SHA256[$NFPM_ARCH]}  ${dir}/${tgz}" | sha256sum -c - >&2
        tar -xzf "${dir}/${tgz}" -C "${dir}" nfpm
    fi
    echo "${dir}/nfpm"
}

# --- build and stage -----------------------------------------------------------------------
stage="${BUILD_DIR}/stage-${FLAVOUR}"
rm -rf "${stage}"
if [[ "${FLAVOUR}" == egui ]]; then
    target="${BUILD_DIR}/cargo-target"
    cargo build --release --workspace --target-dir "${target}"
    install -Dm755 -t "${stage}/usr/bin" "${target}/release/lumazine" "${target}/release/lumazine-cli"
    (cd "${PROJECT_DIR}/share" && find applications metainfo mime icons -type f) | while read -r f; do
        install -Dm644 "${PROJECT_DIR}/share/${f}" "${stage}/usr/share/${f}"
    done
    install -Dm644 -t "${stage}/usr/share/doc/${NAME}" "${PROJECT_DIR}/README.md" "${PROJECT_DIR}/CHANGELOG.md"
    RPM_EXTRA=(libEGL.so.1 libGL.so.1 libwayland-client.so.0 libxkbcommon.so.0)
    DEB_EXTRA=(libegl1 libgl1 libwayland-client0 libxkbcommon0)
else
    # CMake takes LumaPrint's kde/common from the LumaPrint tree Cargo resolves (cargo metadata).
    cmake_build="${BUILD_DIR}/kde"
    generator=()
    command -v ninja >/dev/null && generator=(-G Ninja)
    cmake -S "${PROJECT_DIR}" -B "${cmake_build}" "${generator[@]}" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr
    cmake --build "${cmake_build}" -j "$(nproc)"
    DESTDIR="${stage}" cmake --install "${cmake_build}" --strip >/dev/null
    install -Dm644 -t "${stage}/usr/share/doc/${NAME}" "${PROJECT_DIR}/README.md" "${PROJECT_DIR}/CHANGELOG.md"
    RPM_EXTRA=()
    DEB_EXTRA=()
fi

# --- dependencies --------------------------------------------------------------------------
binaries=("${stage}"/usr/bin/*)
# RPM: every library a binary links directly by soname, and each symbol version it needs from
# one (rpm's own notation, as its elfdeps writes them).
mapfile -t RPM_DEPENDS < <(
    {
        for b in "${binaries[@]}"; do
            readelf -d "${b}" | sed -n 's/.*Shared library: \[\(.*\)\]/\1()(64bit)/p'
            readelf -V "${b}" | awk '/File: /{for (i = 1; i < NF; i++) if ($i == "File:") file = $(i + 1)}
                /Name: /{for (i = 1; i < NF; i++) if ($i == "Name:") print file "(" $(i + 1) ")(64bit)"}'
        done
        for lib in "${RPM_EXTRA[@]}"; do echo "${lib}()(64bit)"; done
    } | sort -u | grep -v -e '^ld-linux' -e 'GLIBC_PRIVATE'
)
# DEB: dpkg-shlibdeps, which wants a debian/control next to it.
shlib="${BUILD_DIR}/shlibdeps-${FLAVOUR}"
rm -rf "${shlib}" && mkdir -p "${shlib}/debian"
printf 'Source: %s\n\nPackage: %s\nArchitecture: any\n' "${NAME}" "${NAME}" >"${shlib}/debian/control"
deb_line="$(cd "${shlib}" && dpkg-shlibdeps -O "${binaries[@]}" 2>/dev/null)"
IFS=',' read -r -a DEB_DEPENDS <<<"${deb_line#shlibs:Depends=}"
DEB_DEPENDS+=("${DEB_EXTRA[@]}")

yaml_list() {
    local indent="$1"
    shift
    local item
    for item in "$@"; do
        item="${item# }"
        printf '%s- "%s"\n' "${indent}" "${item}"
    done
}

# --- package -------------------------------------------------------------------------------
if [[ "${FLAVOUR}" == egui ]]; then
    summary="Studio for fine-art photo zines and saddle-stitched booklets"
    body="LumaZine lays out photo zines and saddle-stitched booklets in spreads, imposes them
  for double-sided printing and prints them colour-managed in 16 bit through CUPS. A sibling of
  LumaPrint. Contains lumazine (egui interface) and lumazine-cli."
else
    summary="Studio for fine-art photo zines and booklets (KDE Plasma)"
    body="LumaZine for KDE Plasma: lays out photo zines and saddle-stitched booklets in spreads,
  imposes them for double-sided printing and prints them colour-managed in 16 bit through CUPS,
  as a native Qt 6 / KDE Frameworks 6 application. Same projects and settings as lumazine."
fi
config="${BUILD_DIR}/nfpm-${NAME}.yaml"
{
    cat <<YAML
name: ${NAME}
arch: ${ARCH}
platform: linux
version: ${VERSION}
release: 1
section: graphics
priority: optional
maintainer: "${MAINTAINER}"
vendor: colorcube
homepage: https://github.com/colorcube/lumazine
license: GPL-3.0-or-later
description: |-
  ${summary}
  ${body}
recommends:
  - cups-client
scripts:
  postinstall: "${PROJECT_DIR}/packaging/postinstall.sh"
  postremove: "${PROJECT_DIR}/packaging/postinstall.sh"
rpm:
  summary: ${summary}
  group: Applications/Multimedia
contents:
YAML
    # Files only: directory entries would claim /usr/bin & co. in the RPM database.
    (cd "${stage}" && find . -type f | sort) | while read -r f; do
        printf '  - src: "%s"\n    dst: "%s"\n' "${stage}/${f#./}" "/${f#./}"
    done
    cat <<YAML
  - src: "${PROJECT_DIR}/LICENSE"
    dst: "/usr/share/doc/${NAME}/copyright"
    packager: deb
  - src: "${PROJECT_DIR}/LICENSE"
    dst: "/usr/share/licenses/${NAME}/LICENSE"
    packager: rpm
    type: license
overrides:
  deb:
    depends:
YAML
    yaml_list "      " "${DEB_DEPENDS[@]}"
    echo "  rpm:"
    echo "    depends:"
    yaml_list "      " "${RPM_DEPENDS[@]}"
} >"${config}"

NFPM="$(nfpm_bin)"
mkdir -p "${DIST_DIR}"
for packager in deb rpm; do
    "${NFPM}" package --config "${config}" --packager "${packager}" --target "${DIST_DIR}/"
done
if [[ "${FLAVOUR}" == egui ]]; then
    portable="lumazine-${VERSION}-linux-$(uname -m)"
    rm -rf "${BUILD_DIR:?}/${portable}" && mkdir -p "${BUILD_DIR}/${portable}"
    cp -r "${stage}/usr/bin" "${stage}/usr/share" "${BUILD_DIR}/${portable}/"
    rm -rf "${BUILD_DIR}/${portable}/share/doc"
    cp "${PROJECT_DIR}/README.md" "${PROJECT_DIR}/CHANGELOG.md" "${PROJECT_DIR}/LICENSE" "${BUILD_DIR}/${portable}/"
    tar -C "${BUILD_DIR}" -czf "${DIST_DIR}/${portable}.tar.gz" "${portable}"
fi
ls -lh "${DIST_DIR}"
