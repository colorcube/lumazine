#!/usr/bin/env bash
# Installs the packages from dist/ into fresh containers of each supported distribution with its
# own package manager (so every dependency must resolve) and starts the installed programs
# (lumazine-kde --version offscreen, lumazine-cli --help, lumazine linked completely).
# Usage: scripts/test-packages.sh [distro...]
#   distros: ubuntu:24.04 debian:13 ubuntu:26.04 fedora:44 fedora:45 opensuse/tumbleweed
#   (default: all). Ubuntu 24.04 has no KDE Frameworks 6, so it gets lumazine only.
set -uo pipefail
PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST_DIR="${DIST_DIR:-${PROJECT_DIR}/dist}"
ENGINE="${ENGINE:-$(command -v podman || command -v docker)}"
DISTROS=("$@")
((${#DISTROS[@]})) || DISTROS=(ubuntu:24.04 debian:13 ubuntu:26.04 fedora:44 fedora:45 opensuse/tumbleweed)
case "$(uname -m)" in
    x86_64) DEB_ARCH=amd64 RPM_ARCH=x86_64 ;;
    aarch64) DEB_ARCH=arm64 RPM_ARCH=aarch64 ;;
esac
shopt -s nullglob
debs=("${DIST_DIR}"/*_"${DEB_ARCH}".deb)
rpms=("${DIST_DIR}"/*."${RPM_ARCH}".rpm)
if ((${#debs[@]} == 0 && ${#rpms[@]} == 0)); then
    echo "no packages for $(uname -m) in ${DIST_DIR}" >&2
    exit 1
fi

# Prints "<install command>;<programs to check>" for a distribution.
plan() {
    local kde=1 files=() f
    [[ "$1" == ubuntu:24.04 ]] && kde=0
    case "$1" in
        debian:* | ubuntu:*) files=("${debs[@]}") ;;
        *) files=("${rpms[@]}") ;;
    esac
    local list=()
    for f in "${files[@]}"; do
        [[ ${kde} == 0 && "$(basename "${f}")" == lumazine-kde* ]] && continue
        list+=("./dist/$(basename "${f}")")
    done
    case "$1" in
        debian:* | ubuntu:*)
            printf 'export DEBIAN_FRONTEND=noninteractive; apt-get update -qq && apt-get install -y -qq %s' "${list[*]}" ;;
        fedora:*) printf 'dnf install -y -q %s' "${list[*]}" ;;
        opensuse/*) printf 'zypper -n -q install --allow-unsigned-rpm %s' "${list[*]}" ;;
    esac
}

checks='set -e
if command -v lumazine >/dev/null; then
    missing="$(ldd /usr/bin/lumazine | grep "not found" || true)"; [ -z "${missing}" ] || { echo "${missing}"; exit 1; }
    lumazine-cli --help >/dev/null; echo "lumazine ok"
fi
if command -v lumazine-kde >/dev/null; then
    LC_ALL=C.UTF-8 QT_QPA_PLATFORM=offscreen lumazine-kde --version
    test -f /usr/share/lumazine-kde/color-schemes/LumaProDark.colors
fi'

failed=()
for distro in "${DISTROS[@]}"; do
    echo "=== ${distro}"
    image="docker.io/${distro}"
    [[ "${distro}" == */* ]] || image="docker.io/library/${distro}"
    if "${ENGINE}" run --rm -v "${DIST_DIR}:/work/dist:ro,Z" -w /work "${image}" \
        bash -c "set -e; { $(plan "${distro}"); } >/tmp/install.log 2>&1 || { cat /tmp/install.log; exit 1; }; ${checks}"; then
        echo "ok: ${distro}"
    else
        failed+=("${distro}")
    fi
done
if ((${#failed[@]})); then
    echo "FAILED: ${failed[*]}"
    exit 1
fi
echo "all distributions passed"
