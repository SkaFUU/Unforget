// Aufnahmedatum bestimmen – uebernommen aus Sort My Pictures (metadata.js: dateFromName, resolveDate).
// Zeiten sind ms seit 1970 (UTC); Datum ohne Zeitzone (EXIF, Dateiname) gilt als Ortszeit dieses Rechners, wie im Browser.
use chrono::{Datelike, Local, LocalResult, NaiveDate, TimeZone, Timelike, Utc};
use regex::Regex;
use std::sync::LazyLock;

pub const SRC_EXIF: &str = "EXIF";
pub const SRC_VIDEO: &str = "Video-Metadaten";
pub const SRC_NAME: &str = "Dateiname";
pub const SRC_NAME_UTC: &str = "Dateiname (UTC)";
pub const SRC_NAME_DAY: &str = "Dateiname (nur Datum)";
pub const SRC_MTIME: &str = "Änderungsdatum";
/// von Hand korrigiert (nur in der Datenbank, die Datei bleibt unveraendert)
pub const SRC_MANUAL: &str = "von Hand";

static RE_FULL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|\D)((?:19|20)\d{2})[-_.]?(\d{2})[-_.]?(\d{2})[-_ T.]?(\d{2})[-_.:]?(\d{2})[-_.:]?(\d{2})").unwrap()
});
static RE_DAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\D)((?:19|20)\d{2})[-_.]?(\d{2})[-_.]?(\d{2})(?:\D|$)").unwrap());

#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub ms: i64,
    pub src: &'static str,
}

fn valid(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> bool {
    (1990..=2100).contains(&y) && (1..=12).contains(&mo) && (1..=31).contains(&d) && h < 24 && mi < 60 && s < 60
}

/// Ortszeit -> ms. In der Luecke der Sommerzeitumstellung eine Stunde spaeter (wie der Browser).
pub fn local_ms(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<i64> {
    let nd = NaiveDate::from_ymd_opt(y, mo, d)?.and_hms_opt(h, mi, s)?;
    match Local.from_local_datetime(&nd) {
        LocalResult::Single(t) => Some(t.timestamp_millis()),
        LocalResult::Ambiguous(a, _) => Some(a.timestamp_millis()),
        LocalResult::None => Local
            .from_local_datetime(&(nd + chrono::Duration::hours(1)))
            .earliest()
            .map(|t| t.timestamp_millis()),
    }
}

fn utc_ms(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<i64> {
    let nd = NaiveDate::from_ymd_opt(y, mo, d)?.and_hms_opt(h, mi, s)?;
    Some(Utc.from_utc_datetime(&nd).timestamp_millis())
}

fn nums(c: &regex::Captures, n: usize) -> Vec<i64> {
    (1..=n).map(|i| c[i].parse::<i64>().unwrap_or(-1)).collect()
}

/// Datum aus dem Dateinamen (z. B. IMG_20230621_143208.jpg, PXL_… in UTC, WhatsApp nur mit Datum)
pub fn date_from_name(name: &str, utc_prefixes: &[String], mtime: i64) -> Option<Resolved> {
    let upper = name.to_uppercase();
    let utc = utc_prefixes.iter().any(|p| !p.is_empty() && upper.starts_with(&p.to_uppercase()));
    if let Some(c) = RE_FULL.captures(name) {
        let p = nums(&c, 6);
        let (y, mo, d, h, mi, s) = (p[0] as i32, p[1] as u32, p[2] as u32, p[3] as u32, p[4] as u32, p[5] as u32);
        if p.iter().all(|&x| x >= 0) && valid(y, mo, d, h, mi, s) {
            let ms = if utc { utc_ms(y, mo, d, h, mi, s) } else { local_ms(y, mo, d, h, mi, s) };
            if let Some(ms) = ms {
                return Some(Resolved { ms, src: if utc { SRC_NAME_UTC } else { SRC_NAME } });
            }
        }
    }
    if let Some(c) = RE_DAY.captures(name) {
        let p = nums(&c, 3);
        let (y, mo, d) = (p[0] as i32, p[1] as u32, p[2] as u32);
        if p.iter().all(|&x| x >= 0) && valid(y, mo, d, 0, 0, 0) {
            // Nur Datum im Namen (z. B. WhatsApp): Uhrzeit vom Aenderungsdatum, falls gleicher Tag
            let t = Local.timestamp_millis_opt(mtime).single();
            let same = t.map(|t| t.year() == y && t.month() == mo && t.day() == d).unwrap_or(false);
            let ms = if same { Some(mtime) } else { local_ms(y, mo, d, 12, 0, 0) };
            if let Some(ms) = ms {
                return Some(Resolved { ms, src: SRC_NAME_DAY });
            }
        }
    }
    None
}

pub struct DateCfg {
    pub utc_prefixes: Vec<String>,
    pub video_date_from_name: bool,
}

impl DateCfg {
    pub fn from_settings(s: &serde_json::Map<String, serde_json::Value>) -> DateCfg {
        let pre = s.get("utcPrefixes").and_then(|v| v.as_str()).unwrap_or("PXL_");
        DateCfg {
            utc_prefixes: pre.split(',').map(|x| x.trim().to_string()).collect(),
            video_date_from_name: s.get("videoDateFromName").and_then(|v| v.as_bool()).unwrap_or(true),
        }
    }
}

/// Endgueltiges Datum: Fotos zuerst EXIF, Videos auf Wunsch zuerst der Dateiname, sonst Aenderungsdatum
pub fn resolve(is_video: bool, name: &str, meta_date: Option<i64>, mtime: i64, cfg: &DateCfg) -> Resolved {
    let from_meta = || meta_date.map(|ms| Resolved { ms, src: if is_video { SRC_VIDEO } else { SRC_EXIF } });
    let from_name = || date_from_name(name, &cfg.utc_prefixes, mtime);
    let r = if is_video && cfg.video_date_from_name { from_name().or_else(from_meta) } else { from_meta().or_else(from_name) };
    r.unwrap_or(Resolved { ms: mtime, src: SRC_MTIME })
}

/// Lokaler Kalendertag als Zahl YYYYMMDD
pub fn day_of(ms: i64) -> i64 {
    match Local.timestamp_millis_opt(ms).earliest() {
        Some(t) => t.year() as i64 * 10000 + t.month() as i64 * 100 + t.day() as i64,
        None => 19700101,
    }
}

/// Lokale Uhrzeit (fuer Anzeigen/Tests)
pub fn local_hms(ms: i64) -> (u32, u32, u32) {
    let t = Local.timestamp_millis_opt(ms).earliest().unwrap();
    (t.hour(), t.minute(), t.second())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cfg() -> DateCfg {
        DateCfg { utc_prefixes: vec!["PXL_".into()], video_date_from_name: true }
    }

    #[test]
    fn full_name() {
        let r = date_from_name("IMG_20230621_143208.jpg", &cfg().utc_prefixes, 0).unwrap();
        assert_eq!(r.src, SRC_NAME);
        assert_eq!(day_of(r.ms), 20230621);
        assert_eq!(local_hms(r.ms), (14, 32, 8));
    }

    #[test]
    fn pixel_is_utc() {
        let r = date_from_name("PXL_20230621_143208123.jpg", &cfg().utc_prefixes, 0).unwrap();
        assert_eq!(r.src, SRC_NAME_UTC);
        assert_eq!(r.ms, Utc.with_ymd_and_hms(2023, 6, 21, 14, 32, 8).unwrap().timestamp_millis());
    }

    #[test]
    fn whatsapp_day_only() {
        let mt = local_ms(2023, 6, 21, 9, 15, 0).unwrap();
        let r = date_from_name("IMG-20230621-WA0003.jpg", &cfg().utc_prefixes, mt).unwrap();
        assert_eq!(r.src, SRC_NAME_DAY);
        assert_eq!(r.ms, mt);
        let r = date_from_name("IMG-20230621-WA0003.jpg", &cfg().utc_prefixes, 0).unwrap();
        assert_eq!(local_hms(r.ms), (12, 0, 0));
    }

    #[test]
    fn invalid_and_order() {
        assert!(date_from_name("DSC01234.JPG", &[], 0).is_none());
        let c = cfg();
        let r = resolve(false, "IMG_20230621_143208.jpg", Some(5), 1, &c);
        assert_eq!(r, Resolved { ms: 5, src: SRC_EXIF });
        let r = resolve(true, "VID_20230621_143208.mp4", Some(5), 1, &c);
        assert_eq!(r.src, SRC_NAME);
        let r = resolve(true, "clip.mp4", None, 7, &c);
        assert_eq!(r, Resolved { ms: 7, src: SRC_MTIME });
    }
}
