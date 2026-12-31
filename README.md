<p align="center"><img src="share/icons/hicolor/scalable/apps/de.colorcube.lumazine.svg" width="112" alt="LumaZine icon"></p>

# LumaZine — Photo Zine & Booklet Studio

> **Language / Sprache:** English | [Deutsch](docs/README.de.md)

**LumaZine** is an **experimental** studio for fine-art photo zines and saddle-stitched booklets on Linux, written in Rust. You lay out photos and text on spreads, LumaZine imposes the pages onto print sheets for saddle stitching and prints them in 16-bit color with ICC profiles through CUPS, with guided manual duplex.

> [!WARNING]
> **Experimental.** LumaZine is a young sibling of [LumaPrint](https://github.com/colorcube/lumaprint) and changes quickly; project files may not stay compatible between versions. Printing is implemented but not yet verified with real prints. Developed on Fedora (KDE Plasma, Wayland) with an Epson SureColor SC-P900.

![LumaZine – spread editor with image pool, sheet list and settings](docs/images/lumazine.png)

LumaZine comes, like LumaPrint, with **two user interfaces on the same core**: the cross-desktop egui application `lumazine` and the native **KDE Plasma** application `lumazine-kde` (Qt 6 / KDE Frameworks 6: KDE menus, docks, shortcuts and colour schemes). Both open the same project files and share their settings.

![LumaZine for KDE Plasma (lumazine-kde)](docs/images/lumazine-kde.png)
*`lumazine-kde` – the native KDE Plasma interface*

## LumaPrint and LumaZine

LumaZine and [LumaPrint](https://github.com/colorcube/lumaprint) are two apps of one family with different jobs:

| | **LumaPrint** | **LumaZine** |
| :--- | :--- | :--- |
| **Makes** | Single fine-art prints: one or more photos per sheet | Photo zines and booklets: pages that are folded and stapled |
| **Layout** | Sheet layouts (standard, collection sheet, templates, gallery wrap, panorama) | Spreads on a page grid with image and text frames, format styles |
| **Output** | Sheets as they are laid out | Pages imposed for saddle stitching, cover and inner paper, manual duplex |
| **Status** | Beta, verified with real prints | Experimental |

LumaZine is built on LumaPrint: it uses LumaPrint's color management (LittleCMS 2, soft proof), image loading, CUPS printing, text layout and its shared user interface parts (themes, docks, image pool, format bar, menus). Both apps look and work alike; an improvement in one of the shared parts reaches both. The shared crates come straight from the LumaPrint repository (see [Development](#development)).

## The Luma family

LumaZine is part of a small family of colour-managed photo tools for Linux and KDE Plasma:

| | |
| :--- | :--- |
| [**LumaPrint**](https://github.com/colorcube/lumaprint) | Fine-art print layout with soft proof and 16-bit ICC colour management through CUPS |
| **LumaZine** (this app) | Photo zines and saddle-stitched booklets, built on LumaPrint |
| [**LumaView**](https://github.com/colorcube/lumaview) | Colour-managed image viewer for KDE Plasma on Wayland: shows photos with their ICC profile, also AVIF and JPEG XL |
| [**KelvinCal**](https://github.com/colorcube/kelvincal) | Display calibration for KDE Plasma on Wayland. It sets the monitor over DDC/CI, measures an ICC profile with ArgyllCMS and activates it in KWin |

KelvinCal gives your monitor the right profile and LumaView shows your photos with it. LumaPrint and LumaZine print them.

## Features

- **Zine geometry in three layers:** print sheet (e.g. A4 landscape), trimmed page (e.g. 140 × 140 mm) and bleed, with a check whether crop and fold marks fit, and a gutter rule for the centre spread.
- **Spreads on a page grid:** page layouts, image frames (fit / fill, pan and zoom, rotate, flip, position in the frame) and text frames edited directly on the page.
- **Text with format styles:** fonts and cuts of the system, size or *fit to frame*, alignment, colour, line and paragraph spacing; styles shared by the text boxes, each box may deviate.
- **Image pool:** add photos (also by drag and drop), place them on frames, swap them by dragging, distribute the pool onto the pages.
- **Imposition for saddle stitching:** page count in steps of four, sheets centred, crop and fold marks.
- **Print and output:** separate cover and inner paper with their own CUPS printer settings (from the printer's PPD), ICC profile and rendering intent; guided manual duplex passes with a calibration sheet printed directly (big outlined side numbers and arrows show whether the sheet was turned the right way); export of all sheets as PNG.
- **Soft proof** with paper white simulation and gamut warning, zoom in real size.
- **Desktop app as LumaPrint:** English and German, KDE themes and fonts, unsaved-changes question, recent projects, undo / redo.

## Quickstart

### 1. Prerequisites (Linux)

- **Display server:** Wayland (recommended) or X11.
- **CUPS** `>= 2.3` for printing.
- **Rust** `>= 1.89` to build from source.

```bash
# Debian / Ubuntu
sudo apt install build-essential pkg-config liblcms2-dev libwayland-dev libxkbcommon-dev libgl1-mesa-dev cups-client

# Fedora
sudo dnf install gcc pkgconf-pkg-config lcms2-devel wayland-devel libxkbcommon-devel mesa-libGL-devel cups-ipptool

# Arch Linux
sudo pacman -S base-devel pkgconf lcms2 wayland libxkbcommon mesa libcups
```

### 2. Install or start

Install the packages from [GitHub Releases](https://github.com/colorcube/lumazine/releases), for x86_64 and aarch64 (arm64). `lumazine` contains the egui interface and `lumazine-cli`, `lumazine-kde` the KDE Plasma interface; both can be installed side by side.

```bash
# Debian 13+, Ubuntu 24.04+ (lumazine-kde: Debian 13+, Ubuntu 26.04+)
sudo apt install ./lumazine_*_amd64.deb ./lumazine-kde_*_amd64.deb
# Fedora 44+, openSUSE Tumbleweed
sudo dnf install ./lumazine-0*.x86_64.rpm ./lumazine-kde-*.x86_64.rpm
sudo zypper install ./lumazine-0*.x86_64.rpm ./lumazine-kde-*.x86_64.rpm
```

Without installing: `lumazine-<version>-linux-x86_64.tar.gz` holds the egui interface, `bin/lumazine`.

Or build and start from a source checkout:

```bash
cargo run --release -p lumazine

./bin/install-desktop              # builds --release and installs into ~/.local/{bin,share}
./bin/install-desktop --uninstall  # removes the installed files
```

**Native KDE Plasma interface (`lumazine-kde`, optional):** built with CMake, which builds the Rust core (`lumazine-ffi`) through cargo and takes the Qt parts shared with `lumaprint-kde` from LumaPrint's `kde/common`. Needs CMake, a C++20 compiler, Qt 6.6+ and the KDE Frameworks 6 development packages:

```bash
# Fedora
sudo dnf install gcc-c++ cmake ninja-build qt6-qtbase-devel kf6-kxmlgui-devel kf6-kconfigwidgets-devel \
    kf6-kcolorscheme-devel kf6-kcoreaddons-devel kf6-ki18n-devel kf6-kwidgetsaddons-devel

cmake -S . -B target/kde -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build target/kde                     # binary: target/kde/lumazine-kde
./target/kde/lumazine-kde                    # start (a project, or photos and folders as arguments)

scripts/install-kde-local.sh                 # installs into ~/.local (PREFIX=… for elsewhere)
scripts/uninstall-kde-local.sh
```

### 3. A first zine

1. **New zine:** *File → New Zine* starts a 12-page 140 × 140 mm zine on A4 landscape; change the sizes under *Settings → Format*.
2. **Add photos:** *Add* in the image pool (or drag files into the window), then drag them onto the frames, or *Pages → Distribute pool onto sheets*.
3. **Lay out:** choose page layouts under *Layout*, drag on an empty area to draw a frame, double-click a frame to write text, choose a format style in the format bar.
4. **Print:** *File → Print…* (`Ctrl+P`) opens the *Output* tab; there choose printer, paper and ICC profile for the inner (and cover) paper. Once per printer and paper size, calibrate the duplex offset under *Settings → Duplex calibration…*: print side 1, turn the sheet over, print side 2, hold it against the light and enter the offset it shows; it is kept per printer and paper size. Then run the print passes in order; turn the stack as the duplex assistant says.

### 4. Command line (`lumazine-cli`)

```bash
lumazine-cli new zine.lumazine --title "My Zine" --sheet A4 --trim 140x140 --pages 12
lumazine-cli validate zine.lumazine          # geometry, marks, gutter rule, photos
lumazine-cli impose zine.lumazine            # imposition table and duplex passes
lumazine-cli render-sheets zine.lumazine --out-dir sheets/
lumazine-cli export-calibration zine.lumazine --out-dir calibration/
lumazine-cli print-calibration zine.lumazine --side 1   # duplex calibration sheet, then --side 2 (--cover: cover paper)
lumazine-cli print zine.lumazine --pass inner-fronts --dry-run   # shows the lp commands
```

## Development

```bash
cargo run --release -p lumazine
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

**LumaPrint crates.** `Cargo.toml` takes the shared `lumaprint-*` crates (and LumaPrint's patched `winit`) from the LumaPrint repository on GitHub. To change both apps together, check out LumaPrint next to LumaZine (`../LumaPrint`) and run

```bash
./bin/use-local-lumaprint        # builds against ../LumaPrint (untracked .cargo/config.toml)
./bin/use-local-lumaprint --off  # back to LumaPrint from GitHub
```

`Cargo.lock` may then name the local checkout; CI and releases build without `--locked` and resolve LumaPrint from GitHub.

**Screenshots for checking the UI:** `lumazine --screenshot text|textpanel|menu-file|menu-edit|menu-view|menu-pages|menu-image|menu-settings|menu-help|image|layouts|styles|output|calibration|notices file.ppm [photo]` shows the cover with an edited text box (`textpanel`: with the *Aa…* panel open; `menu-…`: with a menu open) or a selected image frame (with `photo` in it; `layouts` with the *Layout* tab, `styles` with a format style chosen, `output` with the *Output* tab, `calibration` with the duplex calibration dialog, `notices` with an information and an error notice), saves the window as PPM and quits.

**Screenshots of `lumazine-kde`:** `LUMAZINE_KDE_DEMO=<folder with photos> LUMAZINE_KDE_SCENE=text|image|sheets|format|output|calibration LUMAZINE_KDE_SNAPSHOT=<dir> target/kde/lumazine-kde` builds a demo zine, saves `window.png` (and `dialog.png` with the calibration dialog) into `<dir>` and quits.

**Architecture (`L0 → L6`):**

- **L0 / L4 (shared with LumaPrint):** `lumaprint-geom`, `lumaprint-color`, `lumaprint-cms` (LittleCMS 2, 16-bit), `lumaprint-codecs`, `lumaprint-cups`, `lumaprint-doc`, `lumaprint-text`, `lumaprint-i18n`, `lumaprint-ui-kit`
- **L1 `lumazine-doc`:** three-layer geometry, cover and inner paper profiles, image pool, spreads, image and text frames, format styles
- **L2 `lumazine-grid`:** page grid, layout library, gutter rule
- **L2 `lumazine-impose`:** saddle-stitch imposition, sheet centring, mark space check, manual duplex passes and calibration sheet
- **L3 `lumazine-render`:** multithreaded 16-bit renderer with ICC / soft proof pipeline, text and marks
- **L5 `lumazine-engine`:** `ZineSession`, commands with undo / redo, CUPS print passes
- **L6 `lumazine-shell`:** toolkit-independent shell logic shared by the egui and KDE interfaces (selection, canvas interaction, text editing, drop rules, panel view models)
- **L6 `lumazine-ui-egui`, `lumazine`, `lumazine-cli`:** desktop app (`egui` / `eframe`) and command line
- **L6 `lumazine-ffi` + [`apps/lumazine-kde`](apps/lumazine-kde):** C ABI of the core and the native KDE Plasma / Qt 6 interface (built with CMake; the Qt parts shared with `lumaprint-kde` come from LumaPrint's `kde/common`)

## License

[GPL-3.0-or-later](LICENSE)
