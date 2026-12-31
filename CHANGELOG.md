# Changelog

## Unreleased

- Packages for x86_64 and aarch64, built on the oldest supported system and tested by installing them on Ubuntu 24.04 and 26.04, Debian 13, Fedora 44 and 45 and openSUSE Tumbleweed: `lumazine` (egui) built on Ubuntu 24.04, `lumazine-kde` now also as `.deb` and as one `.rpm` for Fedora and openSUSE, built on Debian 13 (Qt 6.8, KDE Frameworks 6.13); the `.fc45` package needed Qt 6.12. Dependencies come from the binaries (`scripts/build-packages.sh`); the `.rpm` asks for the Qt and glibc versions the program needs. `lumazine-kde` installs its icon and file type under names of its own, so both packages can be installed side by side.

## 0.1.0 – 2026-12-30

First public, experimental version.

- Zine geometry in three layers (sheet, trimmed page, bleed) with mark space check and gutter rule.
- Spreads on a page grid: page layouts, image frames and text frames edited on the page, format styles with line and paragraph spacing.
- Image pool with drag and drop, swapping photos, distributing the pool onto the pages.
- Saddle-stitch imposition, crop and fold marks.
- Cover and inner paper with their own printer settings from the PPD, ICC profile and rendering intent; guided manual duplex print passes with a calibration sheet; PNG export.
- Menu bar as in LumaPrint: *File | Edit | View | Pages | Image | Settings | Help*, plain texts without symbols. *File → Print…* (`Ctrl+P`) opens the *Output* tab, *Export all sheets as PNG…* has `Ctrl+E`; *Edit → Delete selection* (`Del`); *View* holds the grid view and the *Panels*; the *Image* menu holds the actions of the selected frame (the same entries as its context menu) and *All images*. The language follows the system, as in LumaPrint.
- Soft proof, zoom in real size, English and German, KDE themes, unsaved-changes question, recent projects.
- Borderless printing sends the driver's own borderless option (e.g. Gutenprint `StpFullBleed`), as LumaPrint 0.1.6 does.
- Notices over the bottom centre of the work area: saved, imported, exported; errors (open, save, import, export, commands) stay until closed and can be copied.
- *Settings → Duplex calibration…* prints the calibration sheet directly (or `lumazine-cli print-calibration`): the sheet is laid out on the paper as it comes out of the printer (portrait A4 for an A4 landscape zine sheet): a big outlined side number, an arrow to the edge printed first and the instructions – how to turn the sheet over and how to read the offset – all upright, and the back lands like the zine's backs (also with a long-edge flip). The measured offset is kept in the settings per printer and paper size and can be edited there.
- LumaZine turns a sheet into the orientation of the printer's page itself (90° clockwise) instead of leaving it to the CUPS filter, so it knows where everything lands; the duplex offset is measured and entered on the paper as printed.
- Sheets printed with a margin go to CUPS cut to the PPD's imageable area, as in LumaPrint; the whole sheet was spread over several pages and shifted by the margin.
- `lumazine-cli`: new, validate, impose, render-sheets, export-calibration, print-calibration, print.
- Desktop entry, AppStream metainfo, `.lumazine` file type, `.deb` / `.rpm` / `.tar.gz` packages.
- Spreads move in the sheet list: drag a card onto another (KDE) or use *Move left / Move right* in its context menu; the cover stays first, undo puts them back.
- Sheet list: a placed photo is grabbed on its visible part only (a click on the white rest of a frame no longer picks it up) and, in the KDE version, goes with the pointer as a thumbnail while it is dragged to another frame.
- *Settings → Calibrate screen size…* (was *Calibrate screen…*).
- *View → Workspace background* as in LumaPrint (dark, medium, light grey, white); the egui version keeps the theme's colour until one is chosen.
- Native KDE Plasma interface `lumazine-kde` (Qt 6 / KDE Frameworks 6), like `lumaprint-kde`: KDE menus, toolbar, docks, shortcuts and colour schemes; a wide-gamut, 10-bit canvas tagged with the monitor's colour space under Wayland; text edited on the page; the same projects and settings as `lumazine`. Built with CMake (`scripts/install-kde-local.sh`); Fedora `.rpm` `lumazine-kde`. The toolkit-independent shell logic moved into `lumazine-shell`, the C ABI is `lumazine-ffi`, the translations are `lumazine-i18n`. Pool rows, sheet list cards and the base of the canvas (zoom, rulers, notice) are shared with `lumaprint-kde` (LumaPrint's `kde/common`). It ships the Luma colour schemes *Luma Pro* and *Luma Studio* (formerly *LumaPrint Pro/Studio*; a scheme chosen under the old name stays chosen).
