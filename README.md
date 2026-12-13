# DHL Label Cutter

Desktop-Werkzeug (Linux, macOS, Windows) zum Zuschneiden von DHL-Versandlabels auf das Thermo-Format **100 × 150 mm (4×6 Zoll)** – als PNG-Export oder direkter Druck auf einen Systemdrucker.

Die Anwendung ist vollständig lokal: Dateien werden nicht hochgeladen, es gibt kein Konto und keine Cloud-Anbindung.

## Funktionen

- **Eingabe:** PDF (inkl. Multi-Page, jede Seite wird einzeln verarbeitet) sowie PNG, JPG, TIFF und WebP. PDFs werden mit PDFium gerendert; die Textebene wird für Erkennung und Ausrichtung genutzt.
- **Label-Erkennung:** Findet den rechten Labelbereich anhand einer Leerzeile/ eines Trennstrichs zwischen Beleg und Label. Erkennt auch Labels im oberen Bereich (private Paketmarke) und Seiten, die bereits im Zielformat sind. Konfigurierbarer Rand in mm; Fallback auf den standardmäßigen rechten Ausschnitt.
- **Zielformat:** 100 × 150 mm bei wählbarer Auflösung (203 oder 300 DPI). Einpassen mit weißem Rand, ohne Verzerrung. Live-Vorschau in der UI.
- **Auto-Rotation:** Erkennt 0° / 90° / 180° / 270° aus Barcode-Geometrie und Text-/Logo-Position. Manuelle Drehbuttons (↺/↻ 90°) vor Export und Druck.
- **Drucker:** Listet Systemdrucker (CUPS auf Linux/macOS, PowerShell auf Windows), Favoriten mit Stern markieren (persistente Konfiguration), direkt drucken oder PNG speichern.
- **UI:** Drag & Drop mit sichtbarer Ablagefläche, übersichtliche Gruppen in der Seitenleiste und umschaltbares Hell-/Dunkel-Design.
- **Konfiguration:** `config.json` im plattformspezifischen Config-Verzeichnis (z. B. `~/.config/dhl-cutter/config.json`), inklusive Theme-Auswahl.

## Recherche: gängige DHL-Label-Layouts

Vor der Implementierung wurden die verbreiteten Formate und Layouts ausgewertet:

| Variante | Seite | Label | Besonderheit |
| --- | --- | --- | --- |
| DHL Geschäftskunden, Thermo `910-300-400`/`-410` | 103 × 150 mm | komplette Seite | bereits Labelformat |
| DHL Geschäftskunden, Laser `910-300-300` | A6, 105 × 148 mm | komplette Seite | nahe 4×6 |
| DHL Geschäftskunden `910-300-600`/`-610` | 103 × 199 mm | komplette Seite | länger als 4×6 |
| DHL Express / MyDHL+ (Standard) | A4 | Teil der Seite | Label meist oben/rechts, Rest Quittung |
| DHL eCommerce / Marktplätze | A4 | rechte Hälfte | Trennlinie oder Leerstreifen, Barcodes unten |
| Private Paketmarke | A4 (mit oder ohne `/Rotate 90`) | obere Seitehälfte | Label im Seite gedreht, Beleg unten; Schnittlinie mit Scheren-Symbol |

Offiziell von DHL (Geschäftskunden-API, `printFormat`) ausgegebene Formate:

| `printFormat` | Papier / Medium | Maße |
| --- | --- | --- |
| `A4` | Laser A4, Label auf Teil der Seite | 210 × 297 mm |
| `910-300-300` / `-oz` | Laser A5-Bogen | 105 × 148 mm |
| `910-300-700` / `-oz` | Laser A5-Bogen | 105 × 208 mm |
| `910-300-710` | Laser A5-Bogen | 105 × 209 mm |
| `910-300-400` / `-410` | Thermo Faltband / Rolle | 103 × 150 mm |
| `910-300-600` / `-610` | Thermo Faltband / Rolle | 103 × 199 mm |
| (ohne Code) | Kleinpaket / Warenpost International | 100 × 70 mm |

Thermo ist standardmäßig 203 dpi (300 dpi optional bei ZPL); DHL verlangt originalgroße, unskalierte Barcodes. Die private Online-Frankierung liefert grundsätzlich eine A4-Seite; die Marke entspricht etwa der oberen A5-Hälfte und wird je nach Erzeugungsweg mit oder ohne `/Rotate` ausgeliefert. Deshalb deckt der Cutter beide Fälle ab.

Wichtige Erkenntnisse für die Umsetzung:

- DHL erlaubt **kein Verkleinern** der Barcodes; 203 dpi ist Thermo-Standard, 300 dpi liefert deutlich bessere Lesbarkeit. Deshalb wird der Labelbereich ausgeschnitten und erst danach proportional eingepasst.
- Das Label liegt bei A4-PDFs häufig auf der **rechten Seite**, bei der privaten Paketmarke auf der **oberen Hälfte**; die gerenderte Seite kann durch `/Rotate` bereits gedreht sein.
- DHL-Barcode (Leitcode/Identcode) besteht aus senkrechten Balken – ein guter Orientierungsanker für 90°/270°.
- Das DHL-Logo steht im aufrechten Label oben – daher wird es (wenn eine Textebene vorhanden ist) als 180°-Hinweis genutzt.

Quellen (Auswahl): [DHL Parcel DE Shipping – Labelformate](https://developer.dhl.com/api-reference/parcel-de-shipping-post-parcel-germany-v2?lang=en&language_content_entity=en), [DHL AGB Versandbedingungen](https://www.dhl.de/dam/jcr:789bfebe-a53e-4cdf-adda-8e269c3ffc09/dhl-agb-versandbedingungen-en-102026.pdf), [DHL Druckhilfe](https://www.dhl.de/en/privatkunden/hilfe-kundenservice/themen/of-bezahlung/druck.html), [LabelButler: DHL 100×150 mm](https://www.labelbutler.com/anleitung/dhl/), [Zentralabel: 105×148 mm](https://zentralabel.com/label-sizes/105x148mm).

## Download

Fertige, selbstständige Binaries gibt es auf der GitHub-Releases-Seite:

**https://github.com/trstnjmn/dhl-cutter/releases/latest**

| Betriebssystem | Datei | Direkter Download |
| --- | --- | --- |
| Linux x86_64 | `dhl-cutter-linux-x86_64.tar.gz` | [herunterladen](https://github.com/trstnjmn/dhl-cutter/releases/latest/download/dhl-cutter-linux-x86_64.tar.gz) |
| macOS (Apple Silicon) | `dhl-cutter-macos-aarch64.pkg` (Installer) | [herunterladen](https://github.com/trstnjmn/dhl-cutter/releases/latest/download/dhl-cutter-macos-aarch64.pkg) |
| macOS (Apple Silicon, portable) | `dhl-cutter-macos-aarch64.tar.gz` | [herunterladen](https://github.com/trstnjmn/dhl-cutter/releases/latest/download/dhl-cutter-macos-aarch64.tar.gz) |
| macOS (Intel) | `dhl-cutter-macos-x86_64.pkg` (Installer) | [herunterladen](https://github.com/trstnjmn/dhl-cutter/releases/latest/download/dhl-cutter-macos-x86_64.pkg) |
| macOS (Intel, portable) | `dhl-cutter-macos-x86_64.tar.gz` | [herunterladen](https://github.com/trstnjmn/dhl-cutter/releases/latest/download/dhl-cutter-macos-x86_64.tar.gz) |
| Windows x64 | `dhl-cutter-windows-x86_64.zip` | [herunterladen](https://github.com/trstnjmn/dhl-cutter/releases/latest/download/dhl-cutter-windows-x86_64.zip) |

**macOS – automatische Installation:** `.pkg` herunterladen und doppelklicken. Das Installationsprogramm legt `dhl-cutter` unter `/usr/local/bin` ab; danach ist der Befehl `dhl-cutter` im Terminal verfügbar. Falls macOS warnt, Rechtsklick auf die `.pkg` → **Öffnen** wählen, oder im Terminal:

```bash
sudo installer -pkg ~/Downloads/dhl-cutter-macos-aarch64.pkg -target /
dhl-cutter
```

**Portable Variante:** Das `.tar.gz` entpacken und `dhl-cutter` direkt starten. Windows und Linux werden ebenfalls als Archiv ausgeliefert; eine Installation ist dort nicht nötig. PDFium ist bereits in der Binary enthalten. Die App prüft beim Start automatisch, ob eine neuere Version vorliegt (abschaltbar in den Einstellungen). Die `.pkg`-Installer sind nicht mit einem Developer ID-Zertifikat signiert; deshalb kann macOS beim ersten Öffnen eine Warnung zeigen.

## Bedienung

1. **Dateien öffnen** nutzt den nativen Dateimanager des Systems; alternativ PDFs/Bilder direkt in das Fenster ziehen. Bei PDFs erscheint eine Seite pro Eintrag in der Liste.
2. Zuerst wird immer die **Originalseite** angezeigt – mit einem markierten Ausschnitt. Mit **✂ Automatisch zuschneiden** wird der erkannte Labelbereich übernommen und die Ergebnisvorschau gezeigt.
3. Der Ausschnitt lässt sich beliebig nachjustieren: im Originalbild das Rechteck verschieben oder an den vier Ecken ziehen, alternativ X/Y/Breite/Höhe in der linken Spalte eingeben. Mit **Original** / **Ergebnis** zwischen Quelle und fertigem Label umschalten.
4. Auflösung, weißen Rand und Drehung einstellen. **↺ 90° / ↻ 90°** korrigieren die Ausrichtung, **Auto** setzt die manuelle Drehung zurück.
5. Über den Button **☀️ Hell / 🌙 Dunkel** oben rechts das Design wechseln (wird gespeichert).
6. **PNG speichern** öffnet den nativen Speicherdialog, **Auf Drucker drucken** sendet das Bild an den ausgewählten Drucker. Ein Stern neben einem Drucker markiert ihn als Favoriten.

Die Meldung in der Vorschau zeigt, welche Erkennungsmethode verwendet wurde (z. B. Schnittlinie, Leerzeile, „Seite ist bereits im Label-Format“ oder manuell). Bei „Standard-Ausschnitt“ immer die Vorschau kontrollieren. Bereits exportierte Labels im Ziel-Seitenverhältnis werden nicht erneut zugeschnitten.

Im Modus **Original** gibt es zwei Rechteck-Modi:

- **🎯 Seitenverhältnis 2:3:** Das gelbe Rechteck behält beim Skalieren immer das Ziel-Seitenverhältnis; die physische Ausgabe bleibt 100 × 150 mm.
- **✏️ Frei:** Das Rechteck lässt sich über die ganze Seite aufziehen, verschieben und an den vier Ecken frei skalieren; X/Y/B/H erlauben die exakte Nachjustierung. Im 2:3-Modus werden B/H automatisch gekoppelt.

Die Drehbuttons (↺/↻ 90°) drehen die **Originalansicht selbst** mitsamt dem Ausschnitt; anschließend wird die Ausrichtung aus der (mitgedrehten) Textebene neu erkannt. Die automatische Erkennung nutzt die Schriftrichtung, um direkt die passende Rotation zu wählen.

Mit **✏️ Manuell zuschneiden** wird genau das aktuelle Rechteck übernommen (ohne automatische Neuerkennung) und als Ergebnis angezeigt. **✂ Automatisch zuschneiden** nutzt die Layout-Erkennung und richtet das Rechteck im festen Modus zentriert auf den erkannten Bereich aus.

## Build / Tests

```bash
cargo build --release
cargo test --all-targets
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
```

PDFium wird beim Build über `pdfium-embed` heruntergeladen und in die Binary eingebettet; zur Laufzeit ist keine externe PDF-Bibliothek nötig. Für Offline-Builds kann `PDFIUM_LIB_DIR` auf ein Verzeichnis mit der passenden `libpdfium.so` / `libpdfium.dylib` / `pdfium.dll` gesetzt werden.

Die anonymisierten Test-Fixtures (synthetische Namen und Sendungsnummern) umfassen eine mehrseitige A4-Datei mit Label rechts, eine quer gedrehte A4-Datei mit Label oben und ein PNG; sie lassen sich jederzeit neu erzeugen:

```bash
python3 scripts/generate_fixtures.py
```

Ein echtes, lokales DHL-PDF kann optional gegen die Pipeline geprüft werden, ohne dass es ins Repository gelangt:

```bash
DHL_SAMPLE_PDF=/pfad/zu/label.pdf cargo test --test integration real_world_sample_pdf -- --ignored --nocapture
```

## Aufbau

```
src/core/       Einlesen, Erkennung, Rotation, Layout, Config, Drucken (UI-frei)
src/app.rs      egui-Oberfläche, Hintergrund-Worker, Vorschau
tests/          Integrationstests mit anonymisierten Fixtures
scripts/        Fixture-Generator
```

## Releases

`.github/workflows/release.yml` baut bei einem `v*`-Tag (oder manuell) Binarys für Linux (x86_64), macOS (arm64 + x86_64) und Windows (x64) und hängt sie als Release-Assets an. `.github/workflows/ci.yml` führt Format-, Clippy- und Testläufe auf allen drei Plattformen aus.

## Veröffentlichung & Updates

Neue Versionen werden ausschließlich über GitHub Releases verteilt:

1. `version` in `Cargo.toml` erhöhen und committen.
2. Tag `v<version>` pushen (z. B. `git tag v0.2.0 && git push origin v0.2.0`).
3. `.github/workflows/release.yml` baut und hängt die vier Assets an:
   `dhl-cutter-linux-x86_64.tar.gz`, `dhl-cutter-macos-aarch64.tar.gz`,
   `dhl-cutter-macos-x86_64.tar.gz`, `dhl-cutter-windows-x86_64.zip`.
   Der Workflow prüft vorher, dass der Tag zur Cargo-Version passt.

Die App fragt beim Start (standardmäßig) die GitHub-Releases-API nach einer neueren Version. Bei Bedarf zeigt sie oben „Update verfügbar“ – mit **⬆ Jetzt installieren** wird das passende Asset geladen, entpackt und die ausführbare Datei ersetzt. Unter Windows übernimmt ein zweiter Prozess derselben Binary den Tausch, weil eine laufende `.exe` nicht überschrieben werden kann; danach startet die neue Version automatisch. **🔄 Update prüfen** löst die Prüfung manuell aus, die Option „Beim Start nach Updates suchen“ in den Einstellungen schaltet sie ab.

## Hinweise / Grenzen

- Die 180°-Erkennung benötigt eine Textebene (DHL-Logo); bei reinen Bildern ist sie nicht zuverlässig möglich – hier hilft der manuelle Knopf.
- Die Erkennung ist heuristisch. Die Vorschau ist vor dem Drucken immer zu prüfen; DHL verlangt unveränderte, vollständig lesbare Barcodes.
- Unter Linux/macOS wird `lp`/`lpstat` (CUPS) benötigt, unter Windows PowerShell. Ohne Drucker bleibt der Export nutzbar.
- Lizenz: MIT OR Apache-2.0. Die eingebettete PDFium-Bibliothek steht unter BSD-3-Clause bzw. Apache-2.0; weitere Hinweise der pdfium-binaries-Archive sind bei der Distribution zu berücksichtigen.
