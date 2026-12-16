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
