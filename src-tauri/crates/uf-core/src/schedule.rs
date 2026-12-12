// Wann die schwere Arbeit beim Einlesen (Gesichter, Inhaltssuche) laufen darf: immer, nur am Ladekabel (Geraete mit
// Akku) und/oder nur in einem Zeitfenster (z. B. 22:00–06:00). Neue Fotos und Vorschaubilder kommen trotzdem sofort.
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Power {
    /// Geraet hat einen Akku (Laptop, Handy)
    pub battery: bool,
    /// Ladekabel/Netzteil angesteckt
    pub ac: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sched {
    pub charging: bool,
    pub window: bool,
    /// Minuten seit Mitternacht
    pub from: u32,
    pub to: u32,
}

/// "22:00" -> 1320
pub fn parse_hm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn fmt_hm(min: u32) -> String {
    format!("{:02}:{:02}", min / 60 % 24, min % 60)
}

/// Liegt now im Fenster [from, to)? Ueber Mitternacht, wenn from > to; gleich = ganzer Tag
pub fn in_window(now: u32, from: u32, to: u32) -> bool {
    if from == to {
        true
    } else if from < to {
        now >= from && now < to
    } else {
        now >= from || now < to
    }
}

impl Sched {
    pub fn from_settings(s: &Map<String, Value>) -> Sched {
        let b = |k: &str| s.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
        let t = |k: &str, d: u32| s.get(k).and_then(|v| v.as_str()).and_then(parse_hm).unwrap_or(d);
        Sched { charging: b("idxCharging"), window: b("idxWindow"), from: t("idxFrom", 22 * 60), to: t("idxTo", 6 * 60) }
    }

    /// Worauf gewartet wird (None = darf laufen): "charger" oder "time:HH:MM" (Beginn des Fensters)
    pub fn wait(&self, now_min: u32, power: Option<Power>) -> Option<String> {
        if self.charging && power.map(|p| p.battery && !p.ac).unwrap_or(false) {
            return Some("charger".into());
        }
        if self.window && !in_window(now_min, self.from, self.to) {
            return Some(format!("time:{}", fmt_hm(self.from)));
        }
        None
    }
}

/// Stromversorgung dieses Geraets (None = unbekannt)
pub fn power() -> Option<Power> {
    crate::platform::power()
}

/// Minuten seit Mitternacht (Ortszeit)
pub fn now_min() -> u32 {
    use chrono::Timelike;
    let t = chrono::Local::now();
    t.hour() * 60 + t.minute()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_and_power() {
        assert!(in_window(23 * 60, 22 * 60, 6 * 60));
        assert!(in_window(5 * 60 + 59, 22 * 60, 6 * 60));
        assert!(!in_window(6 * 60, 22 * 60, 6 * 60));
        assert!(!in_window(12 * 60, 22 * 60, 6 * 60));
        assert!(in_window(13 * 60, 9 * 60, 17 * 60) && !in_window(17 * 60, 9 * 60, 17 * 60));
        assert!(in_window(0, 300, 300));
        assert_eq!(parse_hm("06:30"), Some(390));
        assert_eq!(parse_hm("24:00"), None);
        let s = Sched { charging: true, window: true, from: 22 * 60, to: 6 * 60 };
        let laptop_unplugged = Some(Power { battery: true, ac: false });
        let laptop_plugged = Some(Power { battery: true, ac: true });
        let desktop = Some(Power { battery: false, ac: true });
        assert_eq!(s.wait(23 * 60, laptop_unplugged), Some("charger".into()));
        assert_eq!(s.wait(23 * 60, laptop_plugged), None);
        assert_eq!(s.wait(23 * 60, desktop), None, "ohne Akku zaehlt „nur beim Laden“ nicht");
        assert_eq!(s.wait(12 * 60, laptop_plugged), Some("time:22:00".into()));
        assert_eq!(Sched { charging: false, window: false, from: 0, to: 0 }.wait(12 * 60, laptop_unplugged), None);
    }
}
