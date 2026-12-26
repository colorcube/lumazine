# Changelog

## Unreleased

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
