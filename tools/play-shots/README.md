# Store-Screenshots neu machen (nur Testdaten)

1. Bilder laden (gemeinfrei, NASA, ohne Personen): `node nasa-get.mjs <leerer-ordner>` → JPGs + `credits.json`
2. Kontaktbogen ansehen und Bilder aussuchen: `powershell -File sheet.ps1 -dir <ordner> -out bogen.png > index.txt`
   (keine Personen, keine Logos, keine Schrift); Nummern in `play-fotos.ps1` eintragen.
3. Erfundenes Datum/GPS setzen: `powershell -File play-fotos.ps1 -src <ordner> -out <fotos> -index index.txt`
4. Eigene PC-Testinstanz mit leerem Datenordner starten (`UNFORGET_DATA`, WebView mit `--remote-debugging-port=9224`),
   Fotos als Bibliothek und `src-tauri/crates/uf-core/tests/fixtures/docs` (Kopie) als Dokument-Ordner hinzufügen, einlesen lassen.
   In der Kopie `2024-03-12 Rechnung Musterwerk.pdf` (und `generated.json`) durch eine Rechnung mit Frist in der Zukunft
   ersetzen, sonst zeigt Bild 7 rot „seit … Tagen“:
   `uv run --no-project --python 3.12 --with reportlab==4.4.4 python -I rechnung.py <kopie> [JJJJ-MM-TT] [Tage bis fällig]`
   (ohne Datum: vor 5 Tagen, fällig in 35 Tagen).
   Gesichter prüfen: es müssen 0 sein. Ortsnamen (online) aus lassen.
5. `node playshot.mjs <shots> de` und `node playshot.mjs <shots> en` → 8 Bilder je Sprache, 1080×2400, hell.
6. `node tools/play-pack.mjs --shots <shots>` → `build/play/<version>/`; Quellen in `store/quellen.md` nachtragen.
