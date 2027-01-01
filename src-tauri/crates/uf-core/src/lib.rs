//! Unforget-Kern: alles ausser der Oberflaeche. Bibliothek, Indexierung, Metadaten, Hash, Vorschaubilder, Datenbank.
//! Laeuft ohne Tauri, damit derselbe Code auf Windows, Android und Linux (und in Tests) laeuft.
// die App nutzt dieselbe SQLite-Anbindung (z. B. syncnet.rs)
pub use image;
pub use rusqlite;
pub mod autosync;
pub mod albums;
pub mod analyze;
pub mod audit;
pub mod cachegc;
pub mod changes;
pub mod clip;
pub mod clip_de;
pub mod cluster;
pub mod dates;
pub mod db;
pub mod docfile;
pub mod docs;
pub mod dups;
pub mod edit;
pub mod faces;
pub mod facts;
pub mod fileman;
pub mod fsops;
pub mod gainmap;
pub mod hash;
pub mod index;
pub mod libraries;
pub mod library;
pub mod log;
pub mod meta;
pub mod motion;
pub mod nas;
pub mod ocr;
// 1.1 A5: Word/Excel ansehen
pub mod organize;
pub mod orient;
pub mod packs;
pub mod people;
pub mod phonedirs;
pub mod rules;
pub mod scan;
pub mod schedule;
pub mod search;
pub mod share;
pub mod storage;
pub mod sync;
pub mod syncrules;
pub mod synctarget;
pub mod syncwire;
pub mod docexport;
pub mod textfile;
pub mod thumbs;
pub mod trash;
pub mod unpair;

pub mod platform;
