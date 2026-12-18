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


### Bug

- [x] Wenn man einen Text markiert mit der Maus wir gleichzeitig ein Rahmen aufgezogen. → Rahmen werden nur noch außerhalb von Bild- und Textrahmen aufgezogen (vorher zählten nur Bildrahmen).

## Diverses

- [x] Maus-Spinner wenn Daten geladen werden: Warte-Cursor beim Öffnen, Bilder hinzufügen (Dialog und Drag & Drop), PNG-/Kalibrier-Export und Druckdurchgang (die Arbeit läuft erst, wenn der Cursor sichtbar ist).
- [x] Datei > Beenden (Ctrl+Q)
- [x] letzte Dokumente merken: Datei > Zuletzt geöffnet (10 Einträge, nur vorhandene Dateien, „Liste leeren“), in den Benutzereinstellungen gespeichert.
- [x] Frage bei ungespeichertem Dokument: „Änderungen speichern?“ (Speichern / Nicht speichern / Abbrechen) vor Neu, Öffnen, zuletzt geöffnet, Projekt hineinziehen und Beenden (auch über das Fenster-Schließen). Der Fenstertitel zeigt den Projektnamen und `*` bei Änderungen; Rückgängig bis zum gespeicherten Stand zählt als unverändert.
- [x] Menüeinträge einheitlich wie in KDE-Apps (LumaPrint und LumaZine, gemeinsam im Kit): links Icon-Spalte (Icon, Häkchen oder Radio – oder leer, Text immer gleich eingerückt), rechtsbündig der Shortcut mit übersetzten Tasten (Strg/Umschalt); auch Untermenüs, Überschriften und Kontextmenüs. „Pool auf Bögen verteilen“ steht unter Bearbeiten.

## Später

Die Dokumente scheinen nur Bildpfade zu speichern (gut). Wenn die Bilder verschoben werden, wäre es gut entweder die Pfad- und Dateinamen im Rahmen anzuzeigen und/oder eine Funktion anzubieten welche die Bilder findet.

