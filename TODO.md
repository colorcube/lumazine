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
