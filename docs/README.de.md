<p align="center"><img src="../share/icons/hicolor/scalable/apps/de.colorcube.lumazine.svg" width="112" alt="LumaZine-Icon"></p>

# LumaZine — Photo Zine & Booklet Studio

> **Sprache / Language:** Deutsch | [English](../README.md)

**LumaZine** ist ein **experimentelles** Studio für Fine-Art-Fotozines und rückendrahtgeheftete Hefte unter Linux, geschrieben in Rust. Du legst Fotos und Text auf Doppelseiten an, LumaZine schießt die Seiten für die Rückendrahtheftung auf Druckbögen aus und druckt sie in 16 Bit mit ICC-Profilen über CUPS, mit geführtem manuellem Duplex.

> [!WARNING]
> **Experimentell.** LumaZine ist ein junges Geschwister von [LumaPrint](https://github.com/colorcube/lumaprint) und ändert sich schnell; Projektdateien bleiben zwischen Versionen nicht unbedingt kompatibel. Der Druck ist umgesetzt, aber noch nicht mit echten Drucken geprüft. Entwickelt unter Fedora (KDE Plasma, Wayland) mit einem Epson SureColor SC-P900.

![LumaZine – Doppelseiten-Editor mit Bilder-Pool, Bogenliste und Einstellungen](images/lumazine-de.png)

LumaZine hat wie LumaPrint **zwei Oberflächen auf demselben Kern**: die desktopübergreifende egui-Anwendung `lumazine` und die native **KDE-Plasma**-Anwendung `lumazine-kde` (Qt 6 / KDE Frameworks 6: KDE-Menüs, Docks, Kurzbefehle und Farbschemata). Beide öffnen dieselben Projektdateien und teilen ihre Einstellungen.

![LumaZine für KDE Plasma (lumazine-kde)](images/lumazine-kde-de.png)
*`lumazine-kde` – die native KDE-Plasma-Oberfläche*

## LumaPrint und LumaZine

LumaZine und [LumaPrint](https://github.com/colorcube/lumaprint) sind zwei Apps einer Familie mit verschiedenen Aufgaben:

| | **LumaPrint** | **LumaZine** |
| :--- | :--- | :--- |
| **Macht** | Einzelne Fine-Art-Drucke: ein oder mehrere Fotos pro Bogen | Fotozines und Hefte: Seiten, die gefalzt und geheftet werden |
| **Layout** | Bogen-Layouts (Standard, Sammelbogen, Vorlagen, Galeriekeilrahmen, Panorama) | Doppelseiten auf einem Seitenraster mit Bild- und Textrahmen, Formatvorlagen |
| **Ausgabe** | Bögen so, wie sie angelegt sind | Für Rückendrahtheftung ausgeschossene Seiten, Umschlag- und Innenpapier, manuelles Duplex |
| **Stand** | Beta, mit echten Drucken geprüft | Experimentell |

LumaZine baut auf LumaPrint auf: Es nutzt LumaPrints Farbmanagement (LittleCMS 2, Softproof), das Laden der Bilder, den CUPS-Druck, den Textsatz und die gemeinsamen Teile der Oberfläche (Themes, Docks, Bilder-Pool, Formatleiste, Menüs). Beide Apps sehen gleich aus und bedienen sich gleich; eine Verbesserung an einem gemeinsamen Teil kommt beiden zugute. Die gemeinsamen Crates kommen direkt aus dem LumaPrint-Repository (siehe [Entwicklung](#entwicklung)).

## Die Luma-Familie

LumaZine gehört zu einer kleinen Familie farbverwalteter Foto-Werkzeuge für Linux und KDE Plasma:

| | |
| :--- | :--- |
| [**LumaPrint**](https://github.com/colorcube/lumaprint) | Fine-Art-Drucklayout mit Softproof und 16-Bit-ICC-Farbmanagement über CUPS |
| **LumaZine** (diese App) | Fotozines und rückendrahtgeheftete Hefte, aufgebaut auf LumaPrint |
| [**LumaView**](https://github.com/colorcube/lumaview) | Farbverwalteter Bildbetrachter für KDE Plasma unter Wayland: zeigt Fotos mit ihrem ICC-Profil, auch AVIF und JPEG XL |
| [**KelvinCal**](https://github.com/colorcube/kelvincal) | Monitorkalibrierung für KDE Plasma unter Wayland. Stellt den Monitor per DDC/CI ein, misst ein ICC-Profil mit ArgyllCMS und aktiviert es in KWin |

KelvinCal gibt dem Monitor das richtige Profil, und LumaView zeigt die Fotos damit. LumaPrint und LumaZine drucken sie.

## Funktionen

- **Zine-Geometrie in drei Ebenen:** Druckbogen (z. B. A4 quer), Endformat der Seite (z. B. 140 × 140 mm) und Anschnitt, mit Prüfung, ob Schnitt- und Falzmarken passen, und einer Bund-Regel für die Mitteldoppelseite.
- **Doppelseiten auf einem Seitenraster:** Seitenlayouts, Bildrahmen (einpassen / ausfüllen, verschieben und zoomen, drehen, spiegeln, Position im Rahmen) und Textrahmen, direkt auf der Seite bearbeitet.
- **Text mit Formatvorlagen:** Schriften und Schnitte des Systems, Größe oder *an Rahmen anpassen*, Ausrichtung, Farbe, Zeilen- und Absatzabstand; Vorlagen für alle Textboxen, jede Box darf abweichen.
- **Bilder-Pool:** Fotos hinzufügen (auch per Drag & Drop), auf Rahmen legen, durch Ziehen tauschen, den Pool auf die Seiten verteilen.
- **Ausschießen für Rückendrahtheftung:** Seitenzahl in Viererschritten, Bögen zentriert, Schnitt- und Falzmarken.
- **Druck und Ausgabe:** Umschlag- und Innenpapier getrennt, jeweils mit eigenen CUPS-Druckereinstellungen (aus der PPD des Druckers), ICC-Profil und Rendering-Intent; geführte manuelle Duplex-Durchgänge mit direkt gedrucktem Kalibrierungsblatt (große Umriss-Ziffern und Pfeile zeigen, ob das Blatt richtig gewendet wurde); Export aller Bögen als PNG.
- **Softproof** mit Papierweiß-Simulation und Gamut-Warnung, Zoom in echter Größe.
- **Desktop-App wie LumaPrint:** Deutsch und Englisch, KDE-Themes und -Schriften, Rückfrage bei ungespeicherten Änderungen, zuletzt geöffnete Projekte, Rückgängig / Wiederholen.

## Schnellstart

### 1. Voraussetzungen (Linux)

- **Display-Server:** Wayland (empfohlen) oder X11.
- **CUPS** `>= 2.3` zum Drucken.
- **Rust** `>= 1.89` zum Bauen aus den Quellen.

```bash
# Debian / Ubuntu
sudo apt install build-essential pkg-config liblcms2-dev libwayland-dev libxkbcommon-dev libgl1-mesa-dev cups-client

# Fedora
sudo dnf install gcc pkgconf-pkg-config lcms2-devel wayland-devel libxkbcommon-devel mesa-libGL-devel cups-ipptool

# Arch Linux
sudo pacman -S base-devel pkgconf lcms2 wayland libxkbcommon mesa libcups
```

### 2. Installieren oder starten

Die Pakete aus den [GitHub-Releases](https://github.com/colorcube/lumazine/releases) installieren, für x86_64 und aarch64 (arm64). `lumazine` enthält die egui-Oberfläche und `lumazine-cli`, `lumazine-kde` die KDE-Plasma-Oberfläche; beide lassen sich nebeneinander installieren.

```bash
# Debian 13+, Ubuntu 24.04+ (lumazine-kde: Debian 13+, Ubuntu 26.04+)
sudo apt install ./lumazine_*_amd64.deb ./lumazine-kde_*_amd64.deb
# Fedora 44+, openSUSE Tumbleweed
sudo dnf install ./lumazine-0*.x86_64.rpm ./lumazine-kde-*.x86_64.rpm
sudo zypper install ./lumazine-0*.x86_64.rpm ./lumazine-kde-*.x86_64.rpm
```

Ohne Installation: `lumazine-<Version>-linux-x86_64.tar.gz` enthält die egui-Oberfläche, `bin/lumazine`.

Oder aus dem Quellcode bauen und starten:

```bash
cargo run --release -p lumazine

./bin/install-desktop              # baut --release und installiert nach ~/.local/{bin,share}
./bin/install-desktop --uninstall  # entfernt die installierten Dateien
```

**Native KDE-Plasma-Oberfläche (`lumazine-kde`, optional):** wird mit CMake gebaut, das den Rust-Kern (`lumazine-ffi`) über cargo baut und die mit `lumaprint-kde` geteilten Qt-Teile aus LumaPrints `kde/common` nimmt. Braucht CMake, einen C++20-Compiler, Qt 6.6+ und die Entwicklungspakete der KDE Frameworks 6:

```bash
# Fedora
sudo dnf install gcc-c++ cmake ninja-build qt6-qtbase-devel kf6-kxmlgui-devel kf6-kconfigwidgets-devel \
    kf6-kcolorscheme-devel kf6-kcoreaddons-devel kf6-ki18n-devel kf6-kwidgetsaddons-devel

cmake -S . -B target/kde -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build target/kde                     # Programm: target/kde/lumazine-kde
./target/kde/lumazine-kde                    # starten (ein Projekt oder Fotos und Ordner als Argumente)

scripts/install-kde-local.sh                 # installiert nach ~/.local (PREFIX=… für anderswo)
scripts/uninstall-kde-local.sh
```

### 3. Ein erstes Zine

1. **Neues Zine:** *Datei → Neues Zine* legt ein 12-seitiges Zine mit 140 × 140 mm auf A4 quer an; die Maße stehen unter *Einstellungen → Format*.
2. **Fotos hinzufügen:** *Hinzufügen* im Bilder-Pool (oder Dateien ins Fenster ziehen), dann auf die Rahmen ziehen oder *Seiten → Pool auf Bögen verteilen*.
3. **Gestalten:** Seitenlayouts unter *Layout* wählen, auf freier Fläche einen Rahmen aufziehen, Doppelklick in einen Rahmen für Text, in der Formatleiste eine Formatvorlage wählen.
4. **Drucken:** *Datei → Drucken…* (`Strg+P`) öffnet den Reiter *Ausgabe*; dort Drucker, Papier und ICC-Profil für Innen- (und Umschlag-)Papier wählen. Einmal je Drucker und Papierformat den Duplex-Versatz unter *Einstellungen → Duplex-Kalibrierung…* bestimmen: Seite 1 drucken, Blatt wenden, Seite 2 drucken, gegen das Licht halten und den abgelesenen Versatz eintragen; er wird je Drucker und Papierformat gespeichert. Dann die Druckdurchgänge der Reihe nach starten; den Stapel wenden, wie es der Duplex-Assistent sagt.

### 4. Kommandozeile (`lumazine-cli`)

```bash
lumazine-cli new zine.lumazine --title "Mein Zine" --sheet A4 --trim 140x140 --pages 12
lumazine-cli validate zine.lumazine          # Geometrie, Marken, Bund-Regel, Fotos
lumazine-cli impose zine.lumazine            # Ausschießtabelle und Duplex-Durchgänge
lumazine-cli render-sheets zine.lumazine --out-dir boegen/
lumazine-cli export-calibration zine.lumazine --out-dir kalibrierung/
lumazine-cli print-calibration zine.lumazine --side 1   # Duplex-Kalibrierungsblatt, danach --side 2 (--cover: Umschlagpapier)
lumazine-cli print zine.lumazine --pass inner-fronts --dry-run   # zeigt die lp-Befehle
```

## Entwicklung

```bash
cargo run --release -p lumazine
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

**LumaPrint-Crates.** `Cargo.toml` bezieht die gemeinsamen `lumaprint-*`-Crates (und LumaPrints gepatchtes `winit`) aus dem LumaPrint-Repository auf GitHub. Um beide Apps zusammen zu ändern, LumaPrint neben LumaZine auschecken (`../LumaPrint`) und

```bash
./bin/use-local-lumaprint        # baut gegen ../LumaPrint (nicht eingecheckte .cargo/config.toml)
./bin/use-local-lumaprint --off  # wieder LumaPrint von GitHub
```

`Cargo.lock` nennt dann ggf. den lokalen Checkout; CI und Releases bauen ohne `--locked` und holen LumaPrint von GitHub.

Bildschirmfotos zur Kontrolle der Oberfläche und die Architektur: siehe [README.md](../README.md#development).

## Lizenz

[GPL-3.0-or-later](../LICENSE)
