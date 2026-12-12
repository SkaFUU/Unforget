# Modell für die Inhaltssuche

Unforget findet Fotos auch nach dem, was darauf zu sehen ist („Traktor“, „Pferd“, „Sonnenuntergang“),
in vielen Sprachen. Dafür werden Bilder und Suchtexte mit **SigLIP 2** (Google, Apache 2.0) in denselben
Merkmalsraum gerechnet. Alles läuft lokal.

## Modell bauen

```powershell
powershell -File tools/clip-model/prepare.ps1 [-Uv C:\pfad\uv.exe]
```

Lädt die ONNX-Dateien von `onnx-community/siglip2-base-patch16-224-ONNX` (feste Revision), verkleinert
den Wortschatz des Textmodells (`shrink_text.py`) und legt alles nach `src-tauri/models/siglip2`
(nicht im Git, zu groß). Braucht nur `curl` und [uv](https://docs.astral.sh/uv/); Python und Pakete holt
uv in den Temp-Ordner.

| Datei | Größe | Inhalt |
|---|---|---|
| `vision.onnx` | 60 MB | Bildmodell, Gewichte 4 Bit |
| `text.onnx` | 235 MB | Textmodell, Gewichte 4 Bit/fp16, Wortschatz 8 Bit |
| `tokenizer.json` | 33 MB | Gemma-Tokenizer (256 000 Wörter, über 100 Sprachen) |
| `clip.json` | – | Beschreibung (Bildgröße, Normierung, Kennung) |

Unforget sucht den Ordner zuerst im Datenordner (`models/siglip2`), dann im Programm. So kann das Modell
fest im Installer liegen oder später als Zusatzpaket nachgeladen werden. Ändert sich das Modell, muss die
Kennung `id` in `clip.json` geändert werden: Dann werden die Bildmerkmale neu eingelesen.

## Wie das Modell ausgewählt wurde

Verglichen an 5 063 echten Handyfotos (Vorschaubilder) mit 35 Suchbegriffen auf Deutsch, Englisch,
Französisch, Italienisch und Kroatisch, je 12 beste Treffer als Kontaktbogen angesehen
(`cargo run --release -p uf-core --example clip_compare`):

| Modell | Ergebnis |
|---|---|
| SigLIP 2 B/16 (Google) | am besten, auch bei seltenen Wörtern (Bagger, Mähdrescher) |
| XLM-R + CLIP B/32 (LAION) | gut, aber 1,4 GB und nur ungepackt verfügbar |
| Multilingual CLIP B/32 (sentence-transformers) | klein, aber bei seltenen Wörtern nur Rauschen |

Verkleinerung von SigLIP 2, gemessen als Übereinstimmung der 24 besten Treffer mit dem ungepackten Modell:

| Variante | Übereinstimmung |
|---|---|
| Bildmodell fp16 | 100 % |
| Bildmodell 4 Bit (Gewichte) | 72 % – die Unterschiede sind fast nur die Reihenfolge gleich guter Treffer |
| Bildmodell int8 (dynamisch) | 37 % – deutlich schlechter, nicht verwenden |
| Textmodell fp16 oder q4f16 | wie ungepackt |
| Wortschatz 8 Bit (gewählt) | 97–98 % gegenüber q4f16 |
| Wortschatz 4 Bit | 85 %, bei seltenen Wörtern bis 25 % – nicht verwenden |

## Treffergrenze

SigLIP liefert je Foto eine Ähnlichkeit. Treffer ist ein Foto ab 0,10 oder, wenn es mehr als drei
Standardabweichungen über dem Durchschnitt aller Fotos liegt, ab 0,075 (`uf-core/src/clip.rs`).
Bestimmt mit `cargo run --release -p uf-core --example clip_threshold` (Kontaktbögen knapp über und
unter der Grenze). Standardmäßig zeigt die Suche die besten Treffer zuerst, so stören Grenzfälle am Ende
kaum.

Geschwindigkeit (Prozessor, 11 Threads): Einlesen etwa 13 Fotos/s, Suche etwa 50 ms bei 5 000 Fotos.
