#!/usr/bin/env bash
# Removes what scripts/install-kde-local.sh installed. Settings in ~/.config/lumazine are
# shared with the egui application and stay.
set -euo pipefail

ROOT="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/.." && pwd)"
BUILD_DIR="${BUILD_DIR:-${ROOT}/target/kde-release}"
PREFIX="${PREFIX:-${HOME}/.local}"
MANIFEST="${BUILD_DIR}/install_manifest.txt"

if [[ -f "${MANIFEST}" ]]; then
    files=()
    while IFS= read -r f || [[ -n "$f" ]]; do
        [[ -n "$f" ]] && files+=("$f")
    done <"${MANIFEST}"
else
    files=(
        "${PREFIX}/bin/lumazine-kde"
        "${PREFIX}/share/applications/de.colorcube.lumazine-kde.desktop"
        "${PREFIX}/share/icons/hicolor/scalable/apps/de.colorcube.lumazine-kde.svg"
        "${PREFIX}/share/mime/packages/de.colorcube.lumazine-kde.xml"
    )
fi

for f in "${files[@]}"; do
    if [[ -e "$f" ]]; then
        rm -v -- "$f"
    fi
done

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${PREFIX}/share/applications" >/dev/null 2>&1 || true
fi
if command -v update-mime-database >/dev/null 2>&1 && [[ -d "${PREFIX}/share/mime/packages" ]]; then
    update-mime-database "${PREFIX}/share/mime" >/dev/null 2>&1 || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
    kbuildsycoca6 >/dev/null 2>&1 || true
fi
echo "lumazine-kde removed (settings in ~/.config/lumazine were kept)."
