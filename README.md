# LumaZine — Fine-Art Photo Zine & Booklet Studio

**LumaZine** ist ein in sicherem Rust (`unsafe_code = "forbid"`) entwickeltes Layout-, Ausschieß- und 16-Bit-Druck-Werkzeug für Fine-Art-Fotozines und sattelgeheftete Fotobücher unter Linux.

## Architektur (`L0 → L6`)

- **L0 / L4 (geteilt mit `LumaPrint`):** `lumaprint-geom`, `lumaprint-color`, `lumaprint-cms` (`liblcms2` 16-Bit), `lumaprint-codecs`, `lumaprint-cups`, `lumaprint-i18n`, `lumaprint-ui-kit` (Themes, locale-bewusste Zahlen-/Längenfelder, Menü-Helfer)
- **L1 `lumazine-doc`:** 3-Ebenen-Geometriemodell (`sheet_size`, `trim_size`, `bleed_mm`), getrennte Umschlag-/Inhalts-Papierprofile, Bilderpool, Spreads & minimalistische Text-Slots
- **L2 `lumazine-grid`:** Parametrisches `12 × 12`-Seitenraster, kuratierte Template-Bibliothek, Mittelblatt-Bundschutz (`GutterRule`), Benutzer-Presets
- **L2 `lumazine-impose`:** Sattelheftungs-Ausschießen (`N % 4 == 0`), Bogen-Zentrierung, automatische Schnitt-/Falzmarken-Platzprüfung, geführte manuelle Duplex-Pässe & Kalibrierungsblatt
- **L3 `lumazine-render`:** Multithreaded 16-Bit-Renderer (`rayon`) mit Lanczos3-Resampling, `ab_glyph`-Text-Rendering, Haarlinien-Marken und 16-Bit-ICC/Softproof-Pipeline
- **L5 `lumazine-engine`:** `ZineSession` + Command-Registry mit vollständigem Undo/Redo und CUPS-Druckorchestrierung
- **L6 `lumazine-ui-egui`, `lumazine` & `lumazine-cli`:** Fine-Art Desktop-GUI (`egui`/`eframe`, zweisprachig DE/EN, Studio Dark / Breeze Dark / Breeze Light, Bilderpool + 1-Klick-Bildtausch, Live-Softproof, Manueller Duplex-Assistent) und Headless CLI

## Bauen, Starten & Testen

```bash
cargo run --release -p lumazine
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Bildschirmfoto zur Kontrolle der Oberfläche (Entwicklung): `lumazine --screenshot text|textpanel|menu-file|menu-view|menu-edit|menu-settings|image|layouts|styles|output datei.ppm [foto]` zeigt den Umschlag mit bearbeiteter Textbox (`textpanel`: mit offenem „Aa…“-Panel; `menu-file|menu-view|menu-edit|menu-settings`: mit geöffnetem Menü) bzw. gewähltem Bildrahmen (mit `foto` darin; `layouts` mit dem Dock-Reiter „Layout“, `styles` mit gewählter Formatvorlage, `output` mit dem Reiter „Ausgabe“), speichert das Fenster als PPM und beendet sich.
