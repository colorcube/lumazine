# TODO

## Druck & Ausgabe (Abgleich mit LumaPrint)

LumaZine-Druck ist noch ungetestet. Vor dem ersten Testdruck:

- [ ] **Gemeinsamer Druckweg:** Den CUPS-Versand für ein gerendertes Blatt als gemeinsame Funktion in `lumaprint-cups` anlegen und von beiden Apps nutzen. LumaZine (`execute_print_pass`) fehlen LumaPrints Korrekturen:
  - randlos: `.Borderless`-Seitenformat aus dem PPD bzw. `scaling=100` statt `ppi` – sonst teilt der CUPS-Filter das Bild auf 2×2 Seiten auf
  - Erreichbarkeitsprüfung des Druckers vor dem Versand
  - optionales Dithering beim Spoolen (`to_rgb8_dithered_vec`)
  - ICC-Profil vor dem Druck sicher laden
- [ ] **Druckereinstellungen:** LumaZine hat keine Oberfläche für Medium, Papierzufuhr, Qualität und erweiterte Einstellungen (nur feste Werte im `PaperProfile`). LumaPrints Abschnitt *1. Druckereinstellungen* (`settings_panel/printer.rs`, Auswahl aus dem PPD, Abhängigkeiten Medium ↔ Qualität) als Kit-Baustein nutzen – je einmal für Umschlag- und Innenpapier. Setzt das Druckermodell aus `lumaprint-doc` voraus.
- [ ] **Testdruck** aus LumaZine (Duplex-Kalibrierung, Umschlag + Innenbögen).
- [ ] Export: LumaZine exportiert PNG, LumaPrint hat einen eigenen Export-Tab – nur angleichen, wenn LumaZine mehr braucht.

## Ansicht Zoom

LumaZine hat oben rechts einen Knopf.
LumaPrint hat gar keine Anzeige für Zoom.

Da wir physische Seiten Darstellen könnten wir diese auch in Originalgröße anzeigen, sodass ein A5 Blatt auf dem Monitor tatsächlich genause so groß ist wie ein A5 Blatt.

Aus meiner Sicht wären das 100%.
Man könnte andere Zoomstufen anbieten und natürlioch das bisherige Zoomen per Mausrad.
Zusätzlich bietet man "Einpassen" o.ä. an. Die Seiten werden dann ins aktuelle Fenster passend gezoomt. Das sollte der Standard sein.

Zoomauswahl sollte in der Werkzeugleiste sein (vor Softproof)

**Umgesetzt (beide Apps, gemeinsam im Kit `lumaprint_ui_kit::zoom`):** Zoom-Feld vor dem Softproof mit *Einpassen* (Standard) und 25–600 % der echten Größe; `Strg+Mausrad` zoomt um den Mauszeiger, `Strg++`/`Strg+-` Stufen, `Strg+0` Einpassen; ein Bogen größer als das Fenster lässt sich mit Mausrad / mittlerer Maustaste verschieben. Bildschirmgröße aus der EDID (`/sys/class/drm`, mm aus dem Detailed Timing Descriptor), Zuordnung über die Auflösung (mehrdeutig → Mittelwert, „ungefähr“). Manuelle Kalibrierung unter *Einstellungen → Bildschirm kalibrieren…* (Lineal, 100-mm-Balken) hat Vorrang und wird gespeichert. LumaZine rendert die Vorschau je nach Zoom mit 150–400 dpi.

## Bildpositionierung

Wenn Bilder einen Rahmen nicht ausfüllen werden sie zentriert dargestellt. Vielleicht Optionen anbieten für Ausrichtung: links/rechts, oben/unten, ...?

Das man Rahmen nur aufs Raster legen kann ist richtig. Wenn ein Bild aber zentriert wird, liegt es damit streng genommen nicht mehr auf dem Raster. Eine Ausrichtung wäre sinnvoll.

## Textboxen

Schrift und Textlayout ist wichtig, soll aber so einfach wie möglich sein.

Auswählen von Schriftart und -größe
Option um Schrift automatisch auf Rahmen vergößern (z.B. für Titel)
Ausrichtung: links/mitte/rechts, oben/mitte/unten

Text wird ausschließlich im Layout eingeben. Die Eingabe unter "Layout" entfällt.

Es ist noch die Frage ob es einen richtigen Rich Text Editor gibt, oder ob alle Einstellungen für die gesammte Textbox gelten.

Formatierungsmöglichkeiten sollten direkt über der Textbox eingeblendet werden, schlage ich vor.

**Entscheidung:** ein Format pro Textbox (kein Rich Text).

**Umgesetzt:**
- Stufe 1: gemeinsames Crate `lumaprint-text` (cosmic-text). Bildschirm und Druck setzen den Text identisch (Umbrüche bei jeder Auflösung gleich), Wortumbruch im Rahmen.
- Stufe 2: Bearbeiten direkt auf dem Bogen. Cursor und Auswahl in der Druckschrift (Maus, Doppelklick = Wort, Tastatur inkl. Wort-/Zeilensprünge, Zwischenablage, IME), Tipp-Folgen als ein Undo-Schritt. Formatleiste in der Aktionsleiste über dem Bogen (Bild aktiv: Bildaktionen, Text aktiv: Formatleiste, sonst leer – gleiche Höhe): Schrift (mit Suche), Schnitt (echte Schnitte der Schrift, auch variable Schriften, z. B. Light, SemiBold Italic, Condensed), Größe, „Anpassen“ (an Rahmen), links/mitte/rechts, oben/mitte/unten, Farbe. Die Texteingabe im Layout-Panel ist entfallen.
- Rahmen anlegen: Ziehen auf freier Fläche (mit oder ohne eingeblendetes Raster) legt einen leeren Rahmen an, der Inhalt bestimmt den Typ – Foto hineinziehen = Bildrahmen, Doppelklick oder Lostippen = Textrahmen. Kontextmenü: leerer Rahmen „Als Textrahmen“, leerer Textrahmen „Als Bildrahmen“, Text bearbeiten / aus- und einblenden, „Rahmen löschen“ (auch bei Bildrahmen). Entf entfernt erst das Foto, dann den leeren Rahmen. Ausgeblendete Texte erscheinen auf dem Bogen blass (werden nicht gedruckt). Der Dock-Abschnitt „Rahmen & Text-Slots“ ist entfallen (Anlegen, Größe/Spanne, Pan, Textliste – alles direkt auf dem Bogen).

**Nächster Schritt – Formatvorlagen:** Vorlagen im Projekt (Name + Format; Start: Fließtext, Titel, Untertitel, Bildunterschrift, Kolophon – ersetzen die heutigen Rollen). Jeder Textrahmen hat eine Vorlage (Auswahl links in der Formatleiste); lokale Änderungen sind Abweichungen pro Eigenschaft („Titel +“), mit „Vorlage aktualisieren“ und „Zurücksetzen“. Pflege im Dock (neu, „Neu aus Auswahl“, umbenennen, löschen).

**Offen (Stufe 3):** Schriftnamen in ihrer eigenen Schrift anzeigen; zuletzt/im Projekt verwendete Schriften oben; LumaPrint-Bildunterschriften auf `lumaprint-text` umstellen.


# Notizen

## Ermittlung physische Bildschirmgröße

Ja, das geht auch unter Wayland – allerdings hängen die Zuverlässigkeit und der genaue Weg davon ab, was der jeweilige Wayland-Compositor über das `wl_output`-Protokoll meldet.

### 1. Der direkte Weg über `winit` (und `egui` / `eframe`)

`winit` kapselt die `wl_output`-Events (insbesondere `wl_output::Event::Geometry`) bereits. Allerdings liefert `winit` die Größe nur in **logischen oder physischen Pixeln**, nicht direkt in Millimetern.

**Innerhalb von `egui` (z. B. in `eframe::App::update`):**
Du kannst die aktuelle Pixelgröße und den Skalierungsfaktor über den `egui::Context` abfragen:

```rust
fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
  ctx.input(|i| {
    // Skalierungsfaktor (z. B. 1.0, 1.5, 2.0)
    let pixels_per_point = i.pixels_per_point();

    // Größe des gesamten Monitors in logischen Punkten (Points)
    if let Some(monitor_size_pts) = i.viewport().monitor_size {
      // Umrechnung in physische Pixel:
      let physical_width_px = monitor_size_pts.x * pixels_per_point;
      let physical_height_px = monitor_size_pts.y * pixels_per_point;
    }
  });
}
```

**Direkt über `winit` (falls du `winit` selbst verwaltest):**
Über `window.current_monitor()` oder `event_loop.available_monitors()` erhältst du ein `MonitorHandle`:

```rust
if let Some(monitor) = window.current_monitor() {
  let physical_size = monitor.size(); // winit::dpi::PhysicalSize<u32>
  let scale_factor = monitor.scale_factor(); // f64
}
```

---

### 2. Physische Abmessungen in Millimetern (Zoll / DPI)

`winit` verwirft die Millimeter-Angaben (`physical_width`, `physical_height`), die Wayland eigentlich übermittelt, und berechnet daraus nur intern den `scale_factor`. Wenn du die **echte physische Größe in Millimetern** (z. B. für ein maßstabsgetreues Lineal auf dem Bildschirm) benötigst, hast du unter Wayland zwei Möglichkeiten:

#### Option A: Direkt über `wayland-client` (`wl_output`)
Da `winit` unter Wayland ohnehin `wayland-client` nutzt, kannst du eine eigene Wayland-Verbindung aufbauen (oder den bestehenden Display-Handle über `raw-window-handle` anzapfen) und auf `wl_output` lauschen. Das Event `wl_output::Event::Geometry` liefert exakt `physical_width` und `physical_height` in Millimetern.

#### Option B: Auslesen der EDID-Daten über `/sys/class/drm` (Linux-spezifisch)
Unter Linux legt der Kernel die <Expansion term="EDID">Extended Display Identification Data – ein Datenblock im Monitor, der Hersteller, Auflösung und physische Panel-Maße enthält.</Expansion> jedes angeschlossenen Monitors im Dateisystem ab. Das funktioniert völlig unabhängig davon, ob Wayland, X11 oder ein TTY läuft:

```rust
use std::fs;

fn get_monitors_mm_from_sysfs() -> Vec<(String, u32, u32)> {
  let mut results = Vec::new();
  if let Ok(entries) = fs::read_dir("/sys/class/drm") {
    for entry in entries.flatten() {
      let path = entry.path();
      let edid_path = path.join("edid");
      if let Ok(edid) = fs::read(&edid_path) {
        // Im EDID-Standard stehen Breite und Höhe in cm an Byte 21 und 22
        if edid.len() >= 23 && edid[21] > 0 && edid[22] > 0 {
          let width_mm = (edid[21] as u32) * 10;
          let height_mm = (edid[22] as u32) * 10;
          let name = entry.file_name().to_string_lossy().into_owned();
          results.push((name, width_mm, height_mm));
        }
      }
    }
  }
  results
}
```
*(Hinweis: Für genauere Millimeter-Werte statt Zentimeter müsste man zusätzlich die Detailed Timing Descriptors ab Byte 54 im EDID-Block parsen – dafür gibt es Crates wie `edid-rs`.)*

---

### 3. Einschränkungen unter Wayland

Auch wenn Wayland das Protokoll dafür hat, gibt es in der Praxis drei Fallstricke:

* **0×0 mm bei virtuellen Displays oder fehlerhafter EDID:** Manche Monitore (insbesondere TVs über HDMI, Beamer oder virtuelle Displays in VMs) melden in ihrer EDID `0 mm × 0 mm`. Der Compositor reicht diesen Wert dann unverändert durch.
* **Zuordnung Fenster ↔ Monitor:** Unter Wayland weiß eine Anwendung aus Sicherheitsgründen nicht, wo exakt ihr Fenster auf dem globalen Desktop liegt. Du erfährst über `wl_surface::Event::Enter` lediglich, *auf welchem* Output (Monitor) sich dein Fenster gerade befindet (oder überlappt), und kannst dann dessen `wl_output`-Daten heranziehen.
* **XWayland:** Falls deine `egui`-App nicht nativ auf Wayland, sondern über XWayland läuft, meldet der X-Server oft nur eine einzige große virtuelle Bildschirmfläche, deren physische Maße aus einem festen Standard-DPI-Wert (meist 96 DPI) zurückgerechnet werden. Stelle sicher, dass `winit` mit dem Feature `wayland` kompiliert wird (was bei `eframe` standardmäßig aktiv ist).
