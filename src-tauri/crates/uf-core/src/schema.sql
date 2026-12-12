-- Unforget Datenbank, Version 1
-- Allgemein gehalten: "asset" ist ein Foto, Video oder (spaeter) Dokument. Erkannt wird es ueber den Inhalts-Hash,
-- die Dateien (Pfade) haengen daran. So bleiben Namen, Gesichter und Alben beim Verschieben erhalten.

CREATE TABLE root(
  id        INTEGER PRIMARY KEY,
  kind      TEXT    NOT NULL DEFAULT 'folder',   -- folder | mediastore (Android)
  path      TEXT    NOT NULL UNIQUE,
  label     TEXT,
  area      TEXT    NOT NULL DEFAULT 'photos',   -- photos | documents
  recursive INTEGER NOT NULL DEFAULT 1,
  watch     INTEGER NOT NULL DEFAULT 1,
  added     INTEGER NOT NULL,
  last_scan INTEGER,
  last_err  TEXT
);

CREATE TABLE asset(
  id          INTEGER PRIMARY KEY,
  hash        TEXT    NOT NULL UNIQUE,
  size        INTEGER NOT NULL,
  area        TEXT    NOT NULL DEFAULT 'photos',  -- photos | documents (Kassenzettel usw. wandern spaeter hierher)
  kind        TEXT    NOT NULL,                   -- photo | video | doc
  ext         TEXT,
  name        TEXT,                               -- Dateiname (fuer das Datum aus dem Namen)
  mtime       INTEGER,                            -- Aenderungsdatum der Datei (ms)
  meta_date   INTEGER,                            -- Aufnahmezeit aus EXIF / Video-Metadaten (ms UTC)
  taken_at    INTEGER NOT NULL,                   -- endgueltiges Datum (ms UTC)
  day         INTEGER NOT NULL,                   -- lokaler Kalendertag YYYYMMDD
  date_src    TEXT,
  lat REAL, lon REAL,
  make TEXT, model TEXT,
  width INTEGER, height INTEGER, orient INTEGER,
  duration_ms INTEGER,
  thumb       INTEGER NOT NULL DEFAULT 0,         -- 0 fehlt, 1 vorhanden, -1 Fehler
  hidden      INTEGER NOT NULL DEFAULT 0,
  meta_ver    INTEGER NOT NULL DEFAULT 0,
  created     INTEGER NOT NULL,
  updated     INTEGER NOT NULL
);
CREATE INDEX asset_time ON asset(area, taken_at DESC);
CREATE INDEX asset_day  ON asset(day);
CREATE INDEX asset_geo  ON asset(lat, lon) WHERE lat IS NOT NULL;
CREATE INDEX asset_thumb ON asset(thumb) WHERE thumb = 0;

CREATE TABLE file(
  id       INTEGER PRIMARY KEY,
  asset_id INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
  root_id  INTEGER NOT NULL REFERENCES root(id)  ON DELETE CASCADE,
  rel_path TEXT    NOT NULL,                      -- mit "/" getrennt, relativ zur Bibliothek
  dir      TEXT    NOT NULL,                      -- Ordner von rel_path ("" = oberste Ebene)
  size     INTEGER NOT NULL,
  mtime    INTEGER NOT NULL,
  UNIQUE(root_id, rel_path)
);
CREATE INDEX file_asset ON file(asset_id);
CREATE INDEX file_dir   ON file(root_id, dir);

-- Was je Asset noch zu berechnen ist (faces, spaeter ocr …), mit Version des Verfahrens
CREATE TABLE job(
  asset_id INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
  step     TEXT    NOT NULL,
  ver      INTEGER NOT NULL,
  state    INTEGER NOT NULL DEFAULT 0,             -- 0 offen, 1 fertig, -1 Fehler
  err      TEXT,
  PRIMARY KEY(asset_id, step)
);

-- ---------- Gesichter und Personen (M2) ----------
CREATE TABLE face(
  id        INTEGER PRIMARY KEY,
  asset_id  INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
  idx       INTEGER NOT NULL,                     -- Reihenfolge der Erkennung
  x REAL, y REAL, w REAL, h REAL,                 -- relativ 0..1
  score     REAL,
  q         REAL,                                 -- Qualitaet 0..1
  emb       BLOB    NOT NULL,                     -- 128 × f32, normiert
  model_ver INTEGER NOT NULL,
  UNIQUE(asset_id, idx)
);
CREATE TABLE person(
  id      INTEGER PRIMARY KEY,
  name    TEXT    NOT NULL UNIQUE,
  done    INTEGER NOT NULL DEFAULT 0,
  hidden  INTEGER NOT NULL DEFAULT 0,
  cover   INTEGER REFERENCES face(id) ON DELETE SET NULL,
  updated INTEGER NOT NULL
);
CREATE TABLE face_label(
  face_id   INTEGER PRIMARY KEY REFERENCES face(id) ON DELETE CASCADE,
  person_id INTEGER REFERENCES person(id) ON DELETE CASCADE,
  state     TEXT    NOT NULL,                     -- confirmed | none | ignore
  updated   INTEGER NOT NULL
);
CREATE TABLE face_reject(                          -- sicher NICHT diese Person (frueher '!Name')
  face_id   INTEGER NOT NULL REFERENCES face(id) ON DELETE CASCADE,
  person_id INTEGER NOT NULL REFERENCES person(id) ON DELETE CASCADE,
  PRIMARY KEY(face_id, person_id)
);
CREATE TABLE person_lib(                           -- „Personen merken“: nur Merkmale, keine Bilder
  id        INTEGER PRIMARY KEY,
  person_id INTEGER NOT NULL REFERENCES person(id) ON DELETE CASCADE,
  emb       BLOB    NOT NULL
);

-- ---------- Kategorien, Zonen, Alben (M2) ----------
CREATE TABLE category(
  id      TEXT    PRIMARY KEY,                    -- vac | trip | work | c:<id>
  area    TEXT    NOT NULL DEFAULT 'photos',
  builtin INTEGER NOT NULL DEFAULT 0,
  name    TEXT    NOT NULL,
  folder  TEXT,
  color   TEXT,
  rules   TEXT    NOT NULL DEFAULT '{}',          -- Bedingungen als JSON
  ord     INTEGER NOT NULL DEFAULT 0,
  enabled INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE zone(
  id   TEXT PRIMARY KEY,
  type TEXT NOT NULL,                             -- home | ignore | work | named
  name TEXT,
  lat  REAL NOT NULL, lon REAL NOT NULL, r REAL NOT NULL
);
CREATE TABLE album(
  id            INTEGER PRIMARY KEY,
  kind          TEXT    NOT NULL,                 -- auto | manual
  auto_key      TEXT    UNIQUE,                   -- stabile Kennung eines erkannten Ereignisses
  category_id   TEXT,
  override_kind TEXT,
  title         TEXT,
  place         TEXT,
  start INTEGER, end INTEGER,
  lat REAL, lon REAL,
  reviewed      INTEGER NOT NULL DEFAULT 0,
  cover         INTEGER REFERENCES asset(id) ON DELETE SET NULL,
  updated       INTEGER NOT NULL
);
CREATE TABLE album_asset(
  album_id INTEGER NOT NULL REFERENCES album(id) ON DELETE CASCADE,
  asset_id INTEGER NOT NULL REFERENCES asset(id) ON DELETE CASCADE,
  excluded INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(album_id, asset_id)
);

-- ---------- Sonstiges ----------
CREATE TABLE setting(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE geocache(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE journal(                              -- Sortier-Werkzeug: Umsortieren zuruecknehmen (M3)
  id INTEGER PRIMARY KEY, mode TEXT NOT NULL, root_id INTEGER, created INTEGER NOT NULL, data TEXT NOT NULL
);
