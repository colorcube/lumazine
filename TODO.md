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
- Stufe 2: Bearbeiten direkt auf dem Bogen. Cursor und Auswahl in der Druckschrift (Maus, Doppelklick = Wort, Tastatur inkl. Wort-/Zeilensprünge, Zwischenablage, IME), Tipp-Folgen als ein Undo-Schritt. Formatleiste in der Aktionsleiste über dem Bogen (Bild aktiv: Bildaktionen, Text aktiv: Formatleiste, sonst leer – gleiche Höhe): Schrift (mit Suche), Schnitt (echte Schnitte der Schrift, auch variable Schriften: Strichstärke Thin … Black, Breite nur bei Schriften mit mehreren, dazu Knöpfe Fett und Kursiv), Größe, „Anpassen“ (an Rahmen), links/mitte/rechts, oben/mitte/unten, Farbe. Die Texteingabe im Layout-Panel ist entfallen.
- Rahmen anlegen: Ziehen auf freier Fläche (mit oder ohne eingeblendetes Raster) legt einen leeren Rahmen an, der Inhalt bestimmt den Typ – Foto hineinziehen = Bildrahmen, Doppelklick oder Lostippen = Textrahmen. Kontextmenü: leerer Rahmen „Als Textrahmen“, leerer Textrahmen „Als Bildrahmen“, Text bearbeiten / aus- und einblenden, „Rahmen löschen“ (auch bei Bildrahmen). Entf entfernt erst das Foto, dann den leeren Rahmen. Ausgeblendete Texte erscheinen auf dem Bogen blass (werden nicht gedruckt). Der Dock-Abschnitt „Rahmen & Text-Slots“ ist entfallen (Anlegen, Größe/Spanne, Pan, Textliste – alles direkt auf dem Bogen).

- Formatvorlagen (umgesetzt): Vorlagen im Projekt (Name + Format; Start: Fließtext, Titel, Untertitel, Bildunterschrift, Kolophon – ersetzen die heutigen Rollen). Jeder Textrahmen hat eine Vorlage (Auswahl links in der Formatleiste); lokale Änderungen sind Abweichungen pro Eigenschaft („Titel +“), mit „Vorlage aktualisieren“ und „Zurücksetzen“. Pflege im Dock unter Layout → Formatvorlagen (wählen, umbenennen, Format bearbeiten, neu, löschen; Anzahl der Textboxen je Vorlage). Abweichungen werden nicht gespeichert, sondern ergeben sich aus dem Vergleich mit der Vorlage; ändert sich die Vorlage, übernehmen die Boxen den neuen Wert dort, wo sie noch den alten hatten. Alte Projekte bekommen die Standardvorlagen nach Rolle und behalten ihr Aussehen. Neue freie Textrahmen starten als Fließtext.

- Schriftliste: Namen in ihrer eigenen Schrift, zuletzt verwendete Schriften oben (in den Benutzereinstellungen gespeichert). „Serif/Sans/Mono (System)“ folgen der Systemvorgabe (`fc-match`).

**Offen:** LumaPrint-Bildunterschriften auf `lumaprint-text` umstellen.


## Diverses

- [x] Selectboxen in Formatleiste sind nicht gleich hoch. → alle Bedienelemente 22 pt hoch (`bar_spacing` im Kit).
- [ ] Docks sollten besser formatiert werden. LumaPrint verwendet dafür eine tabellarische Anordnung.
- [x] Layout > Formatvorlagen funktioniert, sieht aber etwas unordentlich aus. → Liste als Tabelle (volle Zeilenbreite, Name links, Anzahl Textboxen rechts), „Neue Vorlage“ und „Vorlage löschen“ in einer Zeile, Bearbeitung in einer Karte mit beschrifteten Zeilen (Name, Schrift, Schnitt, Größe, Ausrichtung, Farbe).
- [x] Marken- und Bund-Regel-Selectboxen zeigen den Wert, nicht die Übersetzung des ausgewählten Eintrags.
- [ ] Sollte Außenrand als minimalen Wert den Drucker-Rand haben? Vorschlag: keine harte Grenze, sondern ein Hinweis, wenn Inhalt in den nicht bedruckbaren Bereich ragt.
- [x] Anwenden von Seitenlayouts (Rahmen-Vorgaben) ist unabhängig vom Raster und soll ein eigener Abschnitt im Dock sein. Außerdem ist die Nutzung etwas unklar und sollte überdacht werden. → Abschnitt „Seitenlayouts“: Vorschaubilder im Seitenformat des Projekts (Name im Tooltip), Klick wendet auf die aktive Seite an; aktive Seite per Klick auf die Bogenhälfte, markiert durch einen Balken unter der Seite; Doppelseiten-Layouts als eigene Gruppe, nur wo die Bund-Regel sie erlaubt; das zuletzt angewendete Layout jeder Seite ist hervorgehoben. Beim Wechsel wandern Fotos und Texte (mit Format) in die neuen Rahmen; übrige Fotos zurück in den Pool, übrige Texte bleiben stehen.
- [ ] Später: eigene Seite als Layout speichern.
- [x] Menü Bearbeiten → Alle Bilder: Einpassen, Ausfüllen, Aus den Rahmen entfernen (je ein Rückgängig-Schritt; Zoom und Position werden zurückgesetzt, Drehen/Spiegeln bleiben; entfernte Fotos bleiben im Pool).
- [x] Bogenliste: Fotos per Ziehen zwischen den Vorschaubildern tauschen (auch mit leeren Rahmen); Fotos aus dem Pool landen im getroffenen Rahmen; der Zielrahmen wird beim Ziehen markiert.
- [x] Die grüne Box um das Mittelblatt-Thumbnail ist zuviel. Es gibt dort schon einen Stern.
- [x] Wenn das Raster an ist (Blöcke oder Linien), dann sind die Rahmenlinien kaum zu sehen. → feste Farben auf dem Bogen: Raster hellgrau, Rahmen kräftiges Schiefergrau (1,4 pt).
- [x] Icon für Übernehmen der Einstellungen in Formatvorlage ist unklar. → „Vorlage aus diesem Text aktualisieren“ / „Text auf Vorlage zurücksetzen“ als Einträge in der Vorlagen-Auswahl.

## Theme, Farben und aktiv Status

- [x] Darstellung der aktiven Optionen wie „Rahmen anzeigen“ oder „Raster anzeigen“ sollte so aussehen wie die anderen aktiven Optionen wie „Doppelseite“. Die ausgegrauten Icons sind verwirrend und wirken wie Optionen, die nicht verfügbar sind. → ein Stil für alle Ein/Aus-Zustände (`Tokens::toggle_colors`): an = Akzentfarbe gefüllt, aus = normale Textfarbe, nur Nicht-Verfügbares blass.
- [x] „Anpassen“-Button in der Formatierungsleiste ist schwarz mit KDE-Theme. Bildaktionsicons sind schwarz mit KDE-Theme. → Ursache: fester dunkler Hintergrund (Bogenumgebung `#27292D` in LumaZine, schwarz-transparente Aktionsleiste) mit Theme-Textfarbe; jetzt Theme-Farben (`canvas`, `chrome`).
- [x] Die ausgegraute Darstellung in der Bildaktionsleiste kann entfallen. Der aktuell aktive Modus wird unterstrichen. Das reicht. → ohne Bild bleibt die Leiste leer (beide Apps).
- [x] Die Nutzung von Theme-Farben scheint ziemlich durcheinander. → feste Farben in den Bedienelementen durch Theme-Farben ersetzt, Akzentfarbe einheitlich verwendet (Pro Mittelgrau behält den grauen Akzent); Symbole der Bildaktionsleiste immer in Textfarbe, aktiv = Unterstreichung in Akzentfarbe, Hover = Hintergrund. Aktionsleiste etwas höher (46 pt) mit Trennlinie, gleich hoch bei Bild, Text und leerem Rahmen; alle Elemente gleich hoch (aus der Oberflächenschrift abgeleitet) und vertikal zentriert; „Anpassen“ als ⤢-Knopf, vertikale Ausrichtung als ein Knopf mit Auswahl, damit die Formatleiste über den Bogen passt. Fest bleiben nur Markierungen auf dem Bogen (Auswahl, Anfasser, Raster, Rahmen), damit sie über Papier und Fotos sichtbar sind.
