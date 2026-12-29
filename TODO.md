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
  - [x] Meldungen sichtbar: Hinweise unten mittig über der Arbeitsfläche (Kit `Notices` / `notices_overlay`, auch in LumaPrint). Info verschwindet nach 4 s, Fehler bleiben bis ✕ und lassen sich kopieren.
- [x] Randlos-Branch `fix/gutenprint-borderless` in LumaPrint (Ordo #446, GitHub #7, in LumaPrint 0.1.6 gemergt; `build_cups_request` füllt `borderless_option_key` aus den Druckerfähigkeiten): beim Rebase gehört seine Änderung von `scaling=100` auf `print-scaling=fill` in `set_sheet_raster_options` (gilt dann für beide Apps); das neue Feld `CupsSpoolRequest::borderless_option_key` muss LumaZines `build_cups_request` mit der PPD-Option des Druckers füllen.
- [x] **Duplex-Kalibrierung:** Dialog *Einstellungen → Duplex-Kalibrierung…* (Innen- oder Umschlagpapier), druckt direkt (auch `lumazine-cli print-calibration`); Blatt im Papierformat, wie es aus dem Drucker kommt (A4 hoch bei A4-quer-Bogen): Umriss-Ziffer 1/2, Pfeil zur zuerst gedruckten Kante, Anleitung zum Wenden („oben über unten“ bzw. „links über rechts“) und Ablesen, alles aufrecht. LumaZine dreht Bögen selbst ins Papierformat (90° im Uhrzeigersinn) statt CUPS; der Versatz gilt auf dem gedruckten Blatt. Versatz je Drucker und Papierformat in den App-Einstellungen, im Dialog änderbar und löschbar; der Projekt-Versatz gilt nur noch, wo keiner gemessen ist (CLI). Rückseite liegt wie die Zine-Rückseiten (Fehler bei „lange Kante“ behoben).
- [x] **Druck mit Rand ging auf mehrere Seiten und war versetzt:** LumaZine schickte den ganzen Bogen; jetzt wie LumaPrint nur den bedruckbaren PPD-Bereich (`lumaprint_cups::bordered_spool_crop`, gemeinsam).
- [ ] **Testdruck** aus LumaZine (Duplex-Kalibrierung, Umschlag + Innenbögen).
- [ ] Export: LumaZine exportiert PNG, LumaPrint hat einen eigenen Export-Tab – nur angleichen, wenn LumaZine mehr braucht.



## App

- [x] Icon entwerfen
- [x] Installation wie in LumaPrint
- [ ] Vorbereiten auf Publizierung auf Github – lokal fertig (Git-Abhängigkeit auf LumaPrint, `bin/use-local-lumaprint`, LICENSE, CHANGELOG); offen: LumaPrint pushen, Repo `colorcube/lumazine` anlegen, LumaPrint-Abhängigkeit auf einen Tag festlegen
- [ ] package build und release (gh) wie LumaPrint – Workflows und `nfpm.yaml` fertig; offen: erster Lauf auf GitHub
- [x] README.md ähnlich LumaPrint. LumaZine als experimantelles "Photo Zine & Booklet Studio" beschreiben
- [x] Hinweis in README zu LumaPrint <-> LumaZine
- [x] **KDE-Oberfläche `lumazine-kde`** wie `lumaprint-kde` (Qt 6 / KF6, `apps/lumazine-kde`, `crates/shell`, `crates/ffi`; gemeinsame Qt-Teile aus LumaPrints `kde/common`), rpm-Job im Release-Workflow, `scripts/install-kde-local.sh`.
  - [x] Papier grau, Textboxen violett gefüllt, Lineal/Griffe unscharf: der Arbeitsfläche fehlte der Stencil-Puffer (QPainters GL-Engine füllt sonst gestrichelte Rahmen ganz und blendet das Papier grau); sie fordert ihn jetzt an, Text pixelgenau (`crispText`), der Verschiebe-Griff wird geglättet vorgezeichnet. Bilder-Pool und Bogenliste zeichnen wie egui und skalieren mit dem Dock.
  - [x] Bilder-Pool-Zeilen als gemeinsamer `PoolItemDelegate` in LumaPrints `kde/common`, auch in `lumaprint-kde`. Bogenliste ohne Kartenrahmen und ohne Abstand nach oben wie in `lumaprint-kde`. Werkzeugleiste: Symbole für „Doppelseite“ und „Druckbögen“, „Druckbögen (n)“ beschriftet, „Layout-Raster“ ohne „(12×12)“, eigenes Lineal-Symbol ohne Pfeile.
  - [x] Lineal-Symbol ohne Pfeile auch in `lumaprint-kde`.
  - [x] Bogenliste als gemeinsamer `SheetCardDelegate` in `kde/common` (auch `lumaprint-kde`: kein grauer Schleier auf dem aktiven Bogen, Abstand oben wie LumaZine); Doppelseiten per Drag & Drop und Kontextmenü verschieben (Umschlag bleibt vorn); *Ansicht → Hintergrund des Arbeitsbereichs* (KDE und egui, gemeinsame Einstellung).
  - [x] Bogenliste: Fotos nur auf der sichtbaren Bildfläche anfassen (KDE und egui), in KDE mit Vorschaubild am Mauszeiger. Texte in allen Apps: „Bildschirmgröße kalibrieren…“, Farbschema „Pro (Mittelgrau)“ ohne „wie EPL“.
  - [x] Bildaktionen (KDE, beide Apps): Symbole wie egui – Zuschneiden als zwei Winkel, Spiegeln als Dreiecke an einer Achse, Position im Rahmen mit 9 Positionen (aktuelle gefüllt), Einpassen/Ausfüllen getauscht; LumaZine-Leiste mit Werkzeugleisten-Symbolgröße.
  - [x] Leisten im Arbeitsbereich (`WorkArea` in `kde/common`, innerer `QMainWindow` um die Arbeitsfläche): Bild-Werkzeugleiste an jedem Rand andockbar (LumaZine: zuerst links, mit Zoom-Regler; LumaPrint: oben), Text-/Bogenseiten-Leiste in LumaZine oben oder unten; *Ansicht → Bedienfelder* blendet sie ein/aus, Positionen bleiben gespeichert. Drags über der Arbeitsfläche gehen zuerst an den Arbeitsbereich (seine Leisten), sonst an das Hauptfenster (Docks). Die Leisten docken nur im Arbeitsbereich, nicht neben der Hauptwerkzeugleiste (bewusst so gelassen).
  - [ ] Doppelseiten verschieben auch in der egui-Bogenliste (Ziehen der Karte; dort startet Ziehen bisher nur Fotos aus den Rahmen).
  - [x] Gemeinsame Arbeitsfläche `CanvasBase` in LumaPrints `kde/common` (Fensterformat, Texturen, Zoom/Verschieben, Hinweis, Lineal, `crispText`, Mauszeiger, Dock-Drags). Beide zeichnen direkt ins Fenster (mit Stencil, ohne Multisample-Puffer); gestrichelte Rahmen, Griffe und Verschiebe-Griff sind gemeinsame Funktionen. `lumaprint-kde` ist pixelgleich geprüft; das Lineal von LumaZine hat jetzt dieselben Strichlängen wie LumaPrint.
  - [ ] Auf dem Bildschirm prüfen: Bogenliste im Seitendock, Drag & Drop, Texteingabe mit Umlauten/IME, Druckdurchgänge.
  - [ ] Erster Lauf des Fedora-rpm-Jobs auf GitHub.

## Später

- [ ] **Alle Bilder aus dem Bilder-Pool entfernen** – in allen Apps (LumaPrint und LumaZine, egui und KDE): ein Befehl im Pool (Kontextmenü auf freier Fläche bzw. Bild-Menü) mit Rückfrage; platzierte Bilder verlassen ihre Rahmen, rückgängig machbar. Gehört ins gemeinsame Kit und je eine Aktion in den Shells.

Die Dokumente scheinen nur Bildpfade zu speichern (gut). Wenn die Bilder verschoben werden, wäre es gut entweder die Pfad- und Dateinamen im Rahmen anzuzeigen und/oder eine Funktion anzubieten welche die Bilder findet.

