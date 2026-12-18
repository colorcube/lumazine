# TODO

## Druck & Ausgabe (Abgleich mit LumaPrint)

LumaZine-Druck ist noch ungetestet. Vor dem ersten Testdruck:

- [x] **Gemeinsamer Druckweg:** LumaZine nutzt LumaPrints Korrekturen.
  - randlos: `set_sheet_raster_options` in `lumaprint-cups` (beide Apps): `.Borderless`/`.FB`-Seitenformat aus dem PPD mit `ppi`, sonst `scaling=100` statt `ppi` – kein Aufteilen auf 2×2 Seiten mehr. `ppi` ist jetzt die tatsächliche Render-Auflösung (vorher konnte sie bei < 150 dpi abweichen).
  - Erreichbarkeitsprüfung: steckt in `submit_cups_job`; LumaZine prüft jetzt zusätzlich vor dem Rendern, damit ein nicht erreichbarer Drucker sofort gemeldet wird.
  - Dithering beim Spoolen: in LumaPrint abgeschaltet (`SPOOL_DITHERING_OPTION = false`) – entfällt.
  - ICC-Profil: LumaZine lädt den Profilpfad des Papiers vor dem Rendern und meldet Fehler; ohne Profil steuert der Treiber die Farbe – entspricht LumaPrint.
- [x] **Druckereinstellungen:** Reiter „Ausgabe“ zeigt pro Papier (Innen, optional Umschlag) LumaPrints Abschnitt *Druckereinstellungen* als Kit-Baustein (`printer_settings_section`): Drucker, Medium, Zufuhr, Qualität, Detaillierte Einstellungen, Auswahl aus dem PPD, Medium ↔ Qualität gekoppelt (gemeinsame `PrinterSettings`-Methoden). Das Papierformat ergibt sich aus dem Druckbogen (passendes PPD-Format, randlos aus „Drucker-Rand 0“) und ist nicht wählbar. Papiere ohne bekannten Drucker übernehmen den Standarddrucker. ICC-Profil und Rendering-Intent je Papier in derselben Karte. Ergebnis bzw. Fehler eines Druckdurchgangs steht unter den Druckknöpfen.
  - [ ] Noch offen: eigene Medien (Custom Media, ★) wie in LumaPrint; bisher leere Liste.
  - [ ] `status_message` wird in LumaZine nirgends angezeigt (Fehler bei Speichern, Export, Import bleiben unsichtbar).
- [ ] Randlos-Branch `fix/gutenprint-borderless` in LumaPrint (Ordo #446, GitHub #7): beim Rebase gehört seine Änderung von `scaling=100` auf `print-scaling=fill` in `set_sheet_raster_options` (gilt dann für beide Apps); das neue Feld `CupsSpoolRequest::borderless_option_key` muss LumaZines `build_cups_request` mit der PPD-Option des Druckers füllen.
- [ ] **Testdruck** aus LumaZine (Duplex-Kalibrierung, Umschlag + Innenbögen).
- [ ] Export: LumaZine exportiert PNG, LumaPrint hat einen eigenen Export-Tab – nur angleichen, wenn LumaZine mehr braucht.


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
- Stufe 2: Bearbeiten direkt auf dem Bogen. Cursor und Auswahl in der Druckschrift (Maus, Doppelklick = Wort, Tastatur inkl. Wort-/Zeilensprünge, Zwischenablage, IME), Tipp-Folgen als ein Undo-Schritt. Formatleiste in der Aktionsleiste über dem Bogen (Bild aktiv: Bildaktionen, Text aktiv: Formatleiste, sonst leer – gleiche Höhe): Schrift (mit Suche), Schnitt (echte Schnitte der Schrift, auch variable Schriften: Strichstärke Thin … Black, Breite nur bei Schriften mit mehreren, dazu Knöpfe Fett und Kursiv), Größe, „Anpassen“ (an Rahmen), links/mitte/rechts, oben/mitte/unten, Farbe. Die Texteingabe im Layout-Panel ist entfallen.
- Rahmen anlegen: Ziehen auf freier Fläche (mit oder ohne eingeblendetes Raster) legt einen leeren Rahmen an, der Inhalt bestimmt den Typ – Foto hineinziehen = Bildrahmen, Doppelklick oder Lostippen = Textrahmen. Kontextmenü: leerer Rahmen „Als Textrahmen“, leerer Textrahmen „Als Bildrahmen“, Text bearbeiten / aus- und einblenden, „Rahmen löschen“ (auch bei Bildrahmen). Entf entfernt erst das Foto, dann den leeren Rahmen. Ausgeblendete Texte erscheinen auf dem Bogen blass (werden nicht gedruckt). Der Dock-Abschnitt „Rahmen & Text-Slots“ ist entfallen (Anlegen, Größe/Spanne, Pan, Textliste – alles direkt auf dem Bogen).

- Formatvorlagen (umgesetzt): Vorlagen im Projekt (Name + Format; Start: Fließtext, Titel, Untertitel, Bildunterschrift, Kolophon – ersetzen die heutigen Rollen). Jeder Textrahmen hat eine Vorlage (Auswahl links in der Formatleiste); lokale Änderungen sind Abweichungen pro Eigenschaft („Titel +“), mit „Vorlage aktualisieren“ und „Zurücksetzen“. Pflege im Dock unter Layout → Formatvorlagen (wählen, umbenennen, Format bearbeiten, neu, löschen; Anzahl der Textboxen je Vorlage). Abweichungen werden nicht gespeichert, sondern ergeben sich aus dem Vergleich mit der Vorlage; ändert sich die Vorlage, übernehmen die Boxen den neuen Wert dort, wo sie noch den alten hatten. Alte Projekte bekommen die Standardvorlagen nach Rolle und behalten ihr Aussehen. Neue freie Textrahmen starten als Fließtext.

- Schriftliste: Namen in ihrer eigenen Schrift, zuletzt verwendete Schriften oben (in den Benutzereinstellungen gespeichert). „Serif/Sans/Mono (System)“ folgen der Systemvorgabe (`fc-match`).

**Offen:**

- LumaPrint-Bildunterschriften auf `lumaprint-text` umstellen.
- [x] Zeilenabstand (relativ) und Absatzabstand (relativ): als Vielfaches der Schriftgröße bzw. in Zeilen, in Formatvorlage und „Aa…“-Panel; Absatzabstand im gemeinsamen Satz von `lumaprint-text` (Bildschirm, Cursor und Druck gleich), Abweichungen pro Box wie die übrigen Eigenschaften.
- [x] Formatleiste verschlankt: Vorlage, Fett/Kursiv, Größe + Anpassen, links/mitte/rechts, oben/mitte/unten als drei Knöpfe (kein Popup mehr), Farbe, „Aa…“ (alle Einstellungen in Tabellenform, wie die Vorlagen-Karte). Schrift, Schnitt und Breite nur noch in Vorlage und „Aa…“.

### Bug

- [x] Wenn man einen Text markiert mit der Maus wir gleichzeitig ein Rahmen aufgezogen. → Rahmen werden nur noch außerhalb von Bild- und Textrahmen aufgezogen (vorher zählten nur Bildrahmen).

## Diverses

- Maus-Spinner wenn Daten geladen werden
- letzte Dokumente merken
- Frage bei ungespeichertem Dokument

## Später

Die Dokumente scheinen nur Bildpfade zu speichern (gut). Wenn die Bilder verschoben werden, wäre es gut entweder die Pfad- und Dateinamen im Rahmen anzuzeigen und/oder eine Funktion anzubieten welche die Bilder findet.

