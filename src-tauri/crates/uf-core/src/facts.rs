// Angaben aus dem Text eines Dokuments: Art, Datum, Betrag, Absender, Fristen (zahlen bis, Garantie bis, kuendigen bis, endet).
// Nur Regeln (Schluesselwoerter und Muster, deutsch und englisch), kein Modell: schnell, nachvollziehbar, laeuft ueberall.
// Korrekturen von Hand liegen getrennt (doc.user, doc_due.src='user') und haben immer Vorrang.
use chrono::{Datelike, Duration, Months, NaiveDate};
use regex::Regex;
use std::sync::LazyLock;

/// Version der Regeln (hoeher = alle Dokumente neu auswerten; Korrekturen bleiben)
pub const FACTS_VER: i64 = 2;

/// Arten (Schluessel; die Oberflaeche zeigt deutsche Namen)
pub const TYPES: &[&str] = &["invoice", "receipt", "warranty", "contract", "authority", "bank", "insurance", "health", "vehicle", "other"];
/// Arten von Fristen
pub const DUE_KINDS: &[&str] = &["pay", "warranty", "cancel", "end"];

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Facts {
    pub dtype: Option<&'static str>,
    pub date: Option<NaiveDate>,
    pub amount: Option<f64>,
    pub currency: Option<&'static str>,
    pub sender: Option<String>,
    pub dues: Vec<(&'static str, NaiveDate)>,
    /// Umsatzsteuer je Satz (bis 0.2 fuer die Steuermappe; wird weiter erkannt und gespeichert, nicht mehr gezeigt)
    pub vat: Vec<Vat>,
}

/// Eine Zeile der Umsatzsteuer: Satz in Prozent, Netto, Steuer (Brutto = Netto + Steuer)
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Vat {
    pub rate: f64,
    pub net: f64,
    pub vat: f64,
}

/// Kleinbuchstaben ohne Akzente/Umlaute (ä -> a, ß -> ss), wie die Suche
pub fn fold(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ä' | 'Ä' | 'á' | 'à' | 'â' | 'Á' | 'À' | 'Â' => o.push('a'),
            'ö' | 'Ö' | 'ó' | 'ò' | 'ô' | 'Ó' | 'Ò' | 'Ô' => o.push('o'),
            'ü' | 'Ü' | 'ú' | 'ù' | 'û' | 'Ú' | 'Ù' | 'Û' => o.push('u'),
            'é' | 'è' | 'ê' | 'É' | 'È' | 'Ê' => o.push('e'),
            'ß' => o.push_str("ss"),
            c => o.extend(c.to_lowercase()),
        }
    }
    o
}

// ---------- Art ----------
// "=wort" nur als ganzes Wort, sonst auch in zusammengesetzten Woertern ("Stromrechnung")
const KEYWORDS: &[(&str, &[(&str, i32)])] = &[
    ("invoice", &[("rechnung", 3), ("invoice", 3), ("faktura", 3), ("=rg-nr", 2), ("kundennummer", 1), ("kunden-nr", 1), ("zahlbar", 2), ("zahlungsziel", 2),
        ("nettobetrag", 1), ("leistungszeitraum", 2), ("gutschrift", 2), ("bitte uberweisen", 2), ("ust-id", 1)]),
    ("receipt", &[("kassenbon", 4), ("=bon", 2), ("kassenbeleg", 4), ("quittung", 3), ("=beleg", 2), ("belegnummer", 2), ("=summe", 1), ("=bar", 2), ("gegeben", 2),
        ("ruckgeld", 4), ("wechselgeld", 4), ("=kasse", 2), ("kartenzahlung", 2), ("girocard", 2), ("ec-karte", 2), ("=tse", 3), ("receipt", 3),
        ("fur ihren einkauf", 4), ("kassierer", 3), ("terminal-id", 2), ("bediente sie", 4), ("bedienung", 2), ("=tisch", 2), ("=total", 1)]),
    ("warranty", &[("garantie", 4), ("warranty", 4), ("gewahrleistung", 2), ("seriennummer", 1)]),
    ("contract", &[("vertrag", 3), ("contract", 3), ("agreement", 3), ("laufzeit", 2), ("kundigung", 2), ("vertragspartner", 3), ("vermieter", 2), ("=mieter", 1),
        ("vereinbarung", 2)]),
    ("authority", &[("finanzamt", 5), ("bescheid", 3), ("behorde", 3), ("=amt", 2), ("gemeinde", 2), ("landratsamt", 5), ("magistrat", 3), ("aktenzeichen", 2),
        ("geschaftszeichen", 2), ("rechtsbehelfsbelehrung", 5), ("bundesagentur", 3), ("steuernummer", 1), ("bezirkshauptmannschaft", 5), ("burgeramt", 4),
        ("standesamt", 4), ("meldeamt", 4), ("zollamt", 4), ("=gericht", 2)]),
    ("bank", &[("kontoauszug", 5), ("=saldo", 3), ("kontostand", 3), ("buchungstag", 3), ("valuta", 2), ("=depot", 2), ("sparkasse", 2), ("volksbank", 2),
        ("raiffeisen", 2), ("bank statement", 5), ("kreditkartenabrechnung", 4), ("darlehen", 2), ("dauerauftrag", 2), ("lastschrift", 1)]),
    ("insurance", &[("versicherung", 3), ("=police", 3), ("polizze", 3), ("versicherungsnehmer", 3), ("schadennummer", 3), ("schadensnummer", 3), ("insurance", 3),
        ("selbstbeteiligung", 3)]),
    ("health", &[("=arzt", 3), ("arztin", 3), ("zahnarzt", 3), ("=praxis", 2), ("patient", 3), ("diagnose", 3), ("=rezept", 2), ("krankenkasse", 3), ("=aok", 3),
        ("befund", 3), ("apotheke", 3), ("krankenhaus", 3), ("klinik", 2), ("arbeitsunfahigkeit", 5), ("=impf", 2), ("behandlung", 2), ("physiotherapie", 3)]),
    ("vehicle", &[("=kfz", 3), ("fahrzeug", 2), ("kennzeichen", 3), ("fahrgestell", 3), ("=tuv", 3), ("=dekra", 3), ("hauptuntersuchung", 4), ("werkstatt", 2),
        ("inspektion", 2), ("zulassungsbescheinigung", 5), ("kilometerstand", 3), ("=km-stand", 3), ("pickerl", 3), ("olwechsel", 2)]),
];

static KW_RE: LazyLock<Vec<(&'static str, Vec<(Regex, i32)>)>> = LazyLock::new(|| {
    KEYWORDS
        .iter()
        .map(|(t, kws)| {
            let v = kws
                .iter()
                .map(|(k, p)| {
                    let re = match k.strip_prefix('=') {
                        Some(w) => format!(r"(?:^|[^\p{{L}}\p{{N}}]){}(?:$|[^\p{{L}}\p{{N}}])", regex::escape(w)),
                        None => regex::escape(k),
                    };
                    (Regex::new(&re).unwrap(), *p)
                })
                .collect();
            (*t, v)
        })
        .collect()
});

/// Punkte je Art; mindestens 4 Punkte, sonst keine Art (die Oberflaeche zeigt dann „–“)
fn classify(text: &str, name: &str) -> Option<&'static str> {
    let (t, n) = (fold(text), fold(&name.replace(['_', '-', '.'], " ")));
    let mut best: Option<(&'static str, i32)> = None;
    for (ty, kws) in KW_RE.iter() {
        let mut s = 0;
        for (re, p) in kws {
            s += p * re.find_iter(&t).count().min(2) as i32;
            if re.is_match(&n) {
                s += p * 2;
            }
        }
        if s >= 4 && best.map(|(_, b)| s > b).unwrap_or(true) {
            best = Some((ty, s));
        }
    }
    best.map(|(t, _)| t)
}

// ---------- Datum ----------
static RE_NUM_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{1,2})\s?([./-])\s?(\d{1,2})\s?([./-])\s?(\d{4}|\d{2})").unwrap());
static RE_ISO_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"((?:19|20)\d{2})-(\d{2})-(\d{2})").unwrap());
const MONTHS: &str = "januar|janner|january|februar|february|marz|maerz|march|april|mai|may|juni|june|juli|july|august|september|oktober|october|november|dezember|december|jan|feb|mar|apr|jun|jul|aug|sept|sep|okt|oct|nov|dez|dec";
static RE_DMY_TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(\d{{1,2}})\.?\s*({MONTHS})\.?,?\s*((?:19|20)\d{{2}})")).unwrap());
static RE_MDY_TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"({MONTHS})\.?\s+(\d{{1,2}})(?:st|nd|rd|th)?,?\s+((?:19|20)\d{{2}})")).unwrap());
static RE_MONTH_YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{1,2})\s?[./]\s?((?:19|20)\d{2})").unwrap());

fn month_no(m: &str) -> Option<u32> {
    let m = m.trim_end_matches('.');
    Some(match m {
        _ if m.starts_with("jan") => 1,
        _ if m.starts_with("feb") => 2,
        _ if m.starts_with("mar") || m.starts_with("mae") => 3,
        _ if m.starts_with("apr") => 4,
        "mai" | "may" => 5,
        _ if m.starts_with("jun") => 6,
        _ if m.starts_with("jul") => 7,
        _ if m.starts_with("aug") => 8,
        _ if m.starts_with("sep") => 9,
        _ if m.starts_with("okt") || m.starts_with("oct") => 10,
        _ if m.starts_with("nov") => 11,
        _ if m.starts_with("dez") || m.starts_with("dec") => 12,
        _ => return None,
    })
}

/// Zeichen vor/nach einer Fundstelle duerfen keine Ziffern sein (sonst Teil einer laengeren Zahl)
fn free(line: &str, a: usize, b: usize) -> bool {
    let before = line[..a].chars().next_back();
    let after = line[b..].chars().next();
    !before.map(|c| c.is_ascii_digit() || c == '.' || c == ',').unwrap_or(false) && !after.map(|c| c.is_ascii_digit()).unwrap_or(false)
}

fn year4(y: &str) -> i32 {
    let n: i32 = y.parse().unwrap_or(0);
    if y.len() == 2 { if n < 80 { 2000 + n } else { 1900 + n } } else { n }
}

#[derive(Debug, Clone)]
struct Found {
    date: NaiveDate,
    /// Text der Zeile vor dem Datum (gefaltet), bei leerer Zeile davor die vorige Zeile
    label: String,
    /// nur Monat/Jahr (z. B. naechste HU 03/2026): Monatsende
    month_only: bool,
}

fn dates_in(lines: &[String]) -> Vec<Found> {
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let mut spans: Vec<(usize, usize, NaiveDate, bool)> = Vec::new();
        for c in RE_ISO_DATE.captures_iter(l) {
            let m = c.get(0).unwrap();
            if free(l, m.start(), m.end()) {
                if let Some(d) = NaiveDate::from_ymd_opt(c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0), c[3].parse().unwrap_or(0)) {
                    spans.push((m.start(), m.end(), d, false));
                }
            }
        }
        for c in RE_NUM_DATE.captures_iter(l) {
            let m = c.get(0).unwrap();
            if !free(l, m.start(), m.end()) || c[2] != c[4] || spans.iter().any(|s| m.start() < s.1 && s.0 < m.end()) {
                continue;
            }
            // zweistellige Jahre nur mit Punkt (12.03.24), "-" und "/" sonst zu oft Nummern
            if c[5].len() == 2 && &c[2] != "." {
                continue;
            }
            let (a, b) = (c[1].parse::<u32>().unwrap_or(0), c[3].parse::<u32>().unwrap_or(0));
            // Tag.Monat.Jahr; mit "/" und Tag > 12 nicht moeglich -> Monat/Tag/Jahr (USA)
            let (d, mo) = if &c[2] == "/" && b > 12 { (b, a) } else { (a, b) };
            if let Some(dt) = NaiveDate::from_ymd_opt(year4(&c[5]), mo, d) {
                spans.push((m.start(), m.end(), dt, false));
            }
        }
        for (re, dmy) in [(&*RE_DMY_TEXT, true), (&*RE_MDY_TEXT, false)] {
            for c in re.captures_iter(l) {
                let m = c.get(0).unwrap();
                if spans.iter().any(|s| m.start() < s.1 && s.0 < m.end()) {
                    continue;
                }
                let (d, mo) = if dmy { (c[1].parse().unwrap_or(0), month_no(&c[2])) } else { (c[2].parse().unwrap_or(0), month_no(&c[1])) };
                if let Some(dt) = mo.and_then(|mo| NaiveDate::from_ymd_opt(c[3].parse().unwrap_or(0), mo, d)) {
                    spans.push((m.start(), m.end(), dt, false));
                }
            }
        }
        // Monat/Jahr nur bei Ablauf-Angaben (HU, gueltig bis)
        if ["hu", "tuv", "gultig", "ablauf", "valid", "expir", "pickerl"].iter().any(|k| l.contains(k)) {
            for c in RE_MONTH_YEAR.captures_iter(l) {
                let m = c.get(0).unwrap();
                if !free(l, m.start(), m.end()) || spans.iter().any(|s| m.start() < s.1 && s.0 < m.end()) {
                    continue;
                }
                let (mo, y) = (c[1].parse::<u32>().unwrap_or(0), c[2].parse::<i32>().unwrap_or(0));
                if let Some(first) = NaiveDate::from_ymd_opt(y, mo, 1) {
                    let last = first.checked_add_months(Months::new(1)).and_then(|d| d.pred_opt()).unwrap_or(first);
                    spans.push((m.start(), m.end(), last, true));
                }
            }
        }
        spans.sort_by_key(|s| s.0);
        for (a, _, d, mo) in spans {
            if !(1990..=2100).contains(&d.year()) {
                continue;
            }
            let mut label = l[..a].trim().to_string();
            if label.chars().filter(|c| c.is_alphabetic()).count() < 2 && i > 0 {
                label = format!("{} {}", lines[i - 1].trim(), label);
            }
            out.push(Found { date: d, label, month_only: mo });
        }
    }
    out
}

/// Welche Frist meint die Beschriftung vor einem Datum? None = keine Frist
fn due_kind(label: &str) -> Option<&'static str> {
    let has = |ks: &[&str]| ks.iter().any(|k| label.contains(k));
    // nur der letzte Teil der Beschriftung zaehlt ("Rechnungsdatum 12.03. … zahlbar bis 26.03." – je Datum die eigene)
    if has(&["kundigung", "kundbar", "kundigen", "cancel"]) && has(&["bis", "zum", "spatestens", "frist", "by", "until"]) {
        return Some("cancel");
    }
    if has(&["garantie", "warranty", "gewahrleistung"]) && has(&["bis", "endet", "until", "ende", "gultig"]) {
        return Some("warranty");
    }
    if has(&["zahlbar", "fallig", "zahlungsziel", "zu zahlen bis", "zahlung bis", "spatestens", "bitte uberweisen", "payable", "due", "pay by"]) {
        return Some("pay");
    }
    if has(&["endet", "lauft ab", "ablauf", "gultig bis", "befristet", "laufzeit bis", "vertragsende", "ende der laufzeit", "nachste hu", "hu:", "tuv",
        "valid until", "expire", "expiry", "pickerl"])
    {
        return Some("end");
    }
    None
}

/// Punkte fuer ein Datum als Dokumentdatum (None = sicher keines, z. B. Geburtsdatum)
fn date_score(label: &str) -> Option<i32> {
    let tail: String = label.chars().rev().take(40).collect::<Vec<_>>().into_iter().rev().collect();
    let has = |k: &str| tail.contains(k);
    if has("geburt") || has("geb.") || has("geboren") || has("birth") {
        return None;
    }
    let mut s = 0;
    for (k, p) in [("rechnungsdatum", 6), ("belegdatum", 6), ("invoice date", 6), ("bescheid vom", 5), ("kaufdatum", 5), ("datum", 4), ("date", 3),
        ("ausgestellt", 3), ("vom", 2), ("den", 1), ("stand", 1)]
    {
        if has(k) {
            s = s.max(p);
        }
    }
    for k in ["lieferdatum", "leistungsdatum", "leistungszeitraum", "lieferung", "seit", "beginn", "ab dem"] {
        if has(k) {
            s -= 2;
        }
    }
    Some(s)
}

// ---------- Betrag ----------
static RE_AMOUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-?(?:\d{1,3}(?:[.' ]\d{3})+,\d{2}|\d{1,3}(?:,\d{3})+\.\d{2}|\d+[.,]\d{2})").unwrap());

fn amounts_in(l: &str) -> Vec<(usize, f64)> {
    let mut v = Vec::new();
    for m in RE_AMOUNT.find_iter(l) {
        let (a, b) = (m.start(), m.end());
        if !free(l, a, b) {
            continue;
        }
        let rest = &l[b..];
        // Teil eines Datums (12.03.2024) oder Prozent
        if rest.starts_with(|c: char| c == '.' || c == ',') && rest[1..].starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        if rest.trim_start().starts_with('%') {
            continue;
        }
        let s: String = m.as_str().chars().filter(|c| !matches!(c, ' ' | '\'')).collect();
        let dec = s.rfind([',', '.']).unwrap();
        let (int, frac) = (&s[..dec], &s[dec + 1..]);
        let int: String = int.chars().filter(|c| c.is_ascii_digit() || *c == '-').collect();
        if let Ok(x) = format!("{int}.{frac}").parse::<f64>() {
            v.push((a, x));
        }
    }
    v
}

fn currency_in(l: &str) -> Option<&'static str> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"€|(?:^|[^a-z])(eur|chf|usd|gbp|fr\.)(?:$|[^a-z])|\$|£").unwrap());
    let c = RE.captures(l)?;
    Some(match c.get(1).map(|m| m.as_str()).unwrap_or(c.get(0).unwrap().as_str()) {
        "€" | "eur" => "EUR",
        "chf" | "fr." => "CHF",
        "$" | "usd" => "USD",
        "£" | "gbp" => "GBP",
        _ => return None,
    })
}

/// Punkte einer Zeile als Gesamtbetrag (None = sicher keiner: Netto, Steuer, Rueckgeld …)
fn amount_score(l: &str) -> Option<i32> {
    let word = |k: &str| {
        l.match_indices(k).any(|(i, _)| {
            !l[..i].chars().next_back().map(char::is_alphanumeric).unwrap_or(false) && !l[i + k.len()..].chars().next().map(char::is_alphanumeric).unwrap_or(false)
        })
    };
    let mut s = 0;
    for (k, p, whole) in [
        ("gesamtbetrag", 10, false), ("rechnungsbetrag", 10, false), ("endbetrag", 10, false), ("zu zahlen", 10, false), ("zahlbetrag", 10, false),
        ("gesamtsumme", 10, false), ("grand total", 10, false), ("amount due", 10, false), ("total due", 10, false),
        ("summe", 8, true), ("total", 8, true), ("gesamt", 8, true), ("brutto", 8, false),
        ("miete", 6, true), ("preis", 6, true), ("kaufpreis", 6, false), ("beitrag", 6, true), ("jahresbeitrag", 6, false), ("nachzahlung", 6, false),
        ("erstattung", 6, false), ("betrag", 6, true), ("amount", 6, true),
        ("bar", 4, true), ("kartenzahlung", 4, false), ("girocard", 4, false), ("visa", 4, true), ("mastercard", 4, false),
    ] {
        if if whole { word(k) } else { l.contains(k) } {
            s = s.max(p);
        }
    }
    // „Gesamtbetrag inkl. MwSt“ ist der Gesamtbetrag, „MwSt 19 %“ oder „Rückgeld“ nicht
    let incl = l.contains("inkl") || l.contains("incl");
    for k in ["zwischensumme", "netto", "mwst", "ust", "steuer", "davon", "rabatt", "gegeben", "ruckgeld", "wechselgeld", "pfand", "subtotal", "tax", "vat", "change"] {
        let tax = matches!(k, "mwst" | "ust" | "steuer" | "tax" | "vat");
        if l.contains(k) && (k.len() > 4 || word(k)) && !(k == "netto" && l.contains("brutto")) && !(tax && (incl || s >= 10)) {
            return None;
        }
    }
    Some(s)
}

// ---------- Absender ----------
static RE_LEGAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[\s,])(?:GmbH|gGmbH|mbH|AG|KG|KGaA|OHG|UG|GbR|SE|e\.\s?K\.|e\.\s?V\.|Ltd\.?|Inc\.?|LLC|S\.A\.|S\.r\.l\.|B\.V\.|Co\.\s?KG|PartG)(?:$|[\s,.·|&)])").unwrap()
});
static RE_DOMAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:www\.|@)([a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,})").unwrap());

/// Teil einer Zeile (Absenderzeilen sind oft „Firma · Strasse · Ort“)
fn segment(l: &str, at: usize) -> String {
    let seps = |c: char| matches!(c, '·' | '|' | '•' | ';' | '\t');
    let start = l[..at].rfind(seps).map(|i| i + l[i..].chars().next().unwrap().len_utf8()).unwrap_or(0);
    let end = l[at..].find(seps).map(|i| at + i).unwrap_or(l.len());
    let mut s = l[start..end].trim();
    // "Firma GmbH, Hauptstrasse 1" -> Teil mit der Rechtsform
    if let Some(i) = s.find(", ") {
        if RE_LEGAL.is_match(&s[..i + 1]) || !s[i..].chars().any(|c| c.is_alphabetic()) {
            s = s[..i].trim();
        }
    }
    clip_len(s.trim_matches(|c: char| c == ',' || c == ':' || c == '-' || c.is_whitespace()))
}

fn clip_len(s: &str) -> String {
    if s.chars().count() > 60 { s.chars().take(60).collect::<String>().trim_end().to_string() } else { s.to_string() }
}

fn sender(lines: &[&str], folded: &[String], dtype: Option<&str>) -> Option<String> {
    let head = lines.len().min(25);
    // 1. ausdruecklich beschriftet
    for (l, f) in lines.iter().zip(folded).take(60) {
        for k in ["absender:", "vermieter:", "aussteller:", "verkaufer:", "rechnungssteller:", "anbieter:", "versicherer:", "from:", "von:"] {
            if let Some(i) = f.trim_start().strip_prefix(k).map(|_| l.len() - l.trim_start().len() + k.chars().count()) {
                let rest = l.chars().skip(i).collect::<String>();
                let s = segment(rest.trim(), 0);
                if s.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
                    return Some(s);
                }
            }
        }
    }
    // 2. Firma mit Rechtsform oben im Dokument
    for l in lines.iter().take(head) {
        if let Some(m) = RE_LEGAL.find(l) {
            let s = segment(l, m.start());
            if s.chars().filter(|c| c.is_alphabetic()).count() >= 4 {
                return Some(s);
            }
        }
    }
    // 3. Behoerde, Kasse, Bank
    for (l, f) in lines.iter().zip(folded).take(head) {
        if let Some(i) = ["finanzamt", "landratsamt", "magistrat", "bezirkshauptmannschaft", "stadt ", "gemeinde ", "krankenkasse", "sparkasse", "volksbank", "raiffeisenbank"]
            .iter()
            .find_map(|k| f.find(k))
        {
            // gefaltete und echte Zeile haben fast dieselbe Laenge; Abschnitt ueber die Zeichenposition suchen
            let at = l.char_indices().nth(f[..i].chars().count()).map(|(b, _)| b).unwrap_or(0);
            let s = segment(l, at);
            if s.chars().filter(|c| c.is_alphabetic()).count() >= 5 {
                return Some(s);
            }
        }
    }
    // 4. Kassenzettel: die erste richtige Zeile ist das Geschaeft
    if dtype == Some("receipt") {
        for (l, f) in lines.iter().zip(folded).take(4) {
            let letters = l.chars().filter(|c| c.is_alphabetic()).count();
            let generic = ["kassenbon", "rechnung", "quittung", "beleg", "willkommen", "herzlich", "welcome", "kopie", "original", "www", "receipt"]
                .iter()
                .any(|k| f.contains(k));
            if letters >= 4 && letters * 2 >= l.chars().filter(|c| !c.is_whitespace()).count() && !generic {
                return Some(segment(l, 0));
            }
        }
    }
    // 5. Internetadresse
    for f in folded.iter().take(80) {
        if let Some(c) = RE_DOMAIN.captures(f) {
            return Some(c[1].to_string());
        }
    }
    None
}

// ---------- Fristen relativ zum Datum ----------
static RE_PAY_DAYS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:innerhalb\s+(?:von\s+)?|zahlungsziel:?\s*|within\s+)(\d{1,3})\s*(?:tagen|tage|days)|(\d{1,3})\s*tage\s+netto").unwrap());
static RE_WARRANTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:garantie|gewahrleistung|warranty)[^\d\n]{0,30}(\d{1,2})\s*(jahre?n?|monate?n?|years?|months?)|(\d{1,2})\s*(jahre?n?|monate?n?|years?|months?)\s*(?:hersteller)?(?:garantie|gewahrleistung|warranty)").unwrap()
});
static RE_NOTICE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"kundigungsfrist[^\d\n]{0,20}(\d{1,2})\s*(monate?n?|wochen?|tage?n?|months?|weeks?|days?)").unwrap());

fn add(d: NaiveDate, n: u32, unit: &str) -> Option<NaiveDate> {
    match unit.chars().next()? {
        'j' | 'y' => d.checked_add_months(Months::new(12 * n)),
        'm' => d.checked_add_months(Months::new(n)),
        'w' => d.checked_add_signed(Duration::weeks(n as i64)),
        _ => d.checked_add_signed(Duration::days(n as i64)),
    }
}
fn sub(d: NaiveDate, n: u32, unit: &str) -> Option<NaiveDate> {
    match unit.chars().next()? {
        'j' | 'y' => d.checked_sub_months(Months::new(12 * n)),
        'm' => d.checked_sub_months(Months::new(n)),
        'w' => d.checked_sub_signed(Duration::weeks(n as i64)),
        _ => d.checked_sub_signed(Duration::days(n as i64)),
    }
}

/// Alles bestimmen. today: fuer die Grenze „Dokumentdatum liegt nicht weit in der Zukunft“.
/// sheet: Tabellen (Haushaltsbuch …) haben viele Daten und Betraege, aber keines davon ist „das“ Datum.
pub fn analyze(text: &str, name: &str, sheet: bool, today: NaiveDate) -> Facts {
    let dtype = classify(text, name);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && *l != "\u{c}").collect();
    let folded: Vec<String> = lines.iter().map(|l| fold(l)).collect();
    if sheet {
        return Facts { dtype, ..Default::default() };
    }
    let mut f = Facts { dtype, sender: sender(&lines, &folded, dtype), ..Default::default() };

    // Daten: Fristen nach ihrer Beschriftung, das Dokumentdatum nach Punkten (gleich viele: das erste)
    let found = dates_in(&folded);
    let mut best: Option<(i32, &Found)> = None;
    for d in &found {
        if let Some(kind) = due_kind(&d.label) {
            if !f.dues.iter().any(|(k, _)| *k == kind) {
                f.dues.push((kind, d.date));
            }
            continue;
        }
        if d.month_only || d.date > today + Duration::days(31) {
            continue;
        }
        if let Some(s) = date_score(&d.label) {
            if best.map(|(b, _)| s > b).unwrap_or(true) {
                best = Some((s, d));
            }
        }
    }
    f.date = best.map(|(_, d)| d.date);
    let all = folded.join("\n");
    // Fristen ohne eigenes Datum: „zahlbar innerhalb 14 Tagen“, „Garantie: 2 Jahre“, „Kündigungsfrist 3 Monate“ (vor dem Ende)
    if let Some(base) = f.date {
        if !f.dues.iter().any(|(k, _)| *k == "pay") {
            if let Some(c) = RE_PAY_DAYS.captures(&all) {
                let n: u32 = c.get(1).or(c.get(2)).unwrap().as_str().parse().unwrap_or(0);
                if (1..=120).contains(&n) {
                    f.dues.push(("pay", base + Duration::days(n as i64)));
                }
            }
        }
        if !f.dues.iter().any(|(k, _)| *k == "warranty") {
            if let Some(c) = RE_WARRANTY.captures(&all) {
                let (n, unit) = match (c.get(1), c.get(2)) {
                    (Some(n), Some(u)) => (n.as_str(), u.as_str()),
                    _ => (c.get(3).unwrap().as_str(), c.get(4).unwrap().as_str()),
                };
                let n: u32 = n.parse().unwrap_or(0);
                if (1..=60).contains(&n) {
                    if let Some(d) = add(base, n, unit) {
                        f.dues.push(("warranty", d));
                    }
                }
            }
        }
    }
    if let Some(end) = f.dues.iter().find(|(k, _)| *k == "end").map(|(_, d)| *d) {
        if !f.dues.iter().any(|(k, _)| *k == "cancel") {
            if let Some(c) = RE_NOTICE.captures(&all) {
                if let Some(d) = c[1].parse().ok().and_then(|n: u32| sub(end, n, &c[2])) {
                    f.dues.push(("cancel", d));
                }
            }
        }
    }

    // Betrag: beste Zeile (gleich gut: der groessere); Kontoauszuege haben keinen „Betrag“
    if dtype != Some("bank") {
        let mut best: Option<(i32, f64, usize)> = None;
        for (i, l) in folded.iter().enumerate() {
            let Some(s) = amount_score(l) else { continue };
            if s == 0 {
                continue;
            }
            let mut v = amounts_in(l);
            let mut at = i;
            // Beschriftung und Betrag in zwei Zeilen (Tabellen, Texterkennung)
            if v.is_empty() && !l.chars().any(|c| c.is_ascii_digit()) {
                if let Some(n) = folded.get(i + 1) {
                    if amount_score(n).is_some() {
                        v = amounts_in(n);
                        at = i + 1;
                    }
                }
            }
            if let Some(&(_, x)) = v.last() {
                if x > 0.0 && best.map(|(bs, bx, _)| s > bs || (s == bs && x > bx)).unwrap_or(true) {
                    best = Some((s, x, at));
                }
            }
        }
        // ohne Beschriftung: groesster Betrag mit Waehrung (nur Rechnung, Kassenbon, Garantie)
        if best.is_none() && matches!(dtype, Some("invoice" | "receipt" | "warranty")) {
            for (i, l) in folded.iter().enumerate() {
                if currency_in(l).is_none() || amount_score(l).is_none() {
                    continue;
                }
                for (_, x) in amounts_in(l) {
                    if x > 0.0 && best.map(|(_, bx, _)| x > bx).unwrap_or(true) {
                        best = Some((0, x, i));
                    }
                }
            }
        }
        if let Some((_, x, i)) = best {
            f.amount = Some(x);
            f.currency = currency_in(&folded[i]).or_else(|| {
                // Waehrung des Dokuments (die haeufigste)
                let mut n: Vec<(&str, usize)> = Vec::new();
                for l in &folded {
                    if let Some(c) = currency_in(l) {
                        match n.iter_mut().find(|(k, _)| *k == c) {
                            Some(e) => e.1 += 1,
                            None => n.push((c, 1)),
                        }
                    }
                }
                n.into_iter().max_by_key(|e| e.1).map(|e| e.0)
            });
        }
        f.vat = vat_lines(&folded, f.amount, &all);
    }
    f
}

// ---------- Umsatzsteuer ----------
static RE_RATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{1,2}(?:[.,]\d{1,2})?)\s*%").unwrap());
static RE_INCL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:inkl\.?|incl\.?|inklusive|enthalten)\s*(\d{1,2}(?:[.,]\d{1,2})?)\s*%\s*(?:mwst|ust|vat|umsatzsteuer)").unwrap());

fn r2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}
/// gleich bis auf Rundung (2 Cent oder 0,6 %)
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.02f64.max(b.abs() * 0.006)
}

/// Steuer-Wort auf der Zeile (nicht Steuernummer, UID …)
fn tax_word(l: &str) -> bool {
    let no = ["steuernummer", "steuer-nr", "steuer nr", "st.-nr", "mwst nr", "mwst-nr", "ust-id", "ust id", "uid", "steuerberater", "senkung"];
    if no.iter().any(|k| l.contains(k)) && !RE_RATE.is_match(l) {
        return false;
    }
    ["mwst", "ust", "u.st", "umsatzsteuer", "mehrwertsteuer", "vat", "tax", "steuer"].iter().any(|k| l.contains(k))
}

/// USt-Zeilen finden: Satz mit % und Betraege, die zum Satz passen (Netto·Satz = Steuer, Netto+Steuer = Brutto).
/// Nur die Steuer bekannt: Netto aus Gesamtbetrag (ein Satz) bzw. aus dem Satz. Ohne Zeile: „inkl. 20 % MwSt“ und
/// steuerfrei aus dem Gesamtbetrag.
fn vat_lines(folded: &[String], total: Option<f64>, all: &str) -> Vec<Vat> {
    let mut found: Vec<(Vat, bool)> = Vec::new(); // (Zeile, Netto bekannt)
    for (i, l) in folded.iter().enumerate() {
        // Zeile mit Steuer-Wort oder Tabellenzeile unter einer Kopfzeile mit Steuer-Wort (Kassenbon: „A 20% 4,17 0,83 5,00“)
        let head = (1..=3).any(|k| i >= k && tax_word(&folded[i - k]) && folded[i - k].contains("netto") || i >= k && folded[i - k].contains("mwst%"));
        if !(tax_word(l) || head) || l.contains("rabatt") || l.contains("senkung") {
            continue;
        }
        let Some(rc) = RE_RATE.captures(l) else { continue };
        let rate: f64 = rc[1].replace(',', ".").parse().unwrap_or(-1.0);
        if !(0.0..=27.0).contains(&rate) {
            continue;
        }
        let after = rc.get(0).unwrap().end();
        let am: Vec<f64> = amounts_in(l).into_iter().filter(|(p, _)| *p >= after).map(|(_, x)| x.abs()).collect();
        let r = rate / 100.0;
        let v = match am.as_slice() {
            [] if rate == 0.0 => continue,
            [] => continue,
            [x] => {
                if rate == 0.0 {
                    (Vat { rate, net: *x, vat: 0.0 }, true)
                } else {
                    (Vat { rate, net: 0.0, vat: *x }, false)
                }
            }
            xs => {
                // Netto, Steuer, Brutto in beliebiger Reihenfolge der letzten drei/zwei Betraege
                let mut hit = None;
                let n = xs.len();
                'outer: for a in 0..n {
                    for b in 0..n {
                        if a == b {
                            continue;
                        }
                        let (x, y) = (xs[a], xs[b]);
                        if near(y, x * r) && y > 0.0 || rate == 0.0 && y == 0.0 {
                            hit = Some(Vat { rate, net: x, vat: y });
                            break 'outer;
                        }
                        if near(y, x * r / (1.0 + r)) && y > 0.0 {
                            hit = Some(Vat { rate, net: r2(x - y), vat: y });
                            break 'outer;
                        }
                    }
                }
                match hit {
                    Some(v) => (v, true),
                    None => continue,
                }
            }
        };
        match found.iter_mut().find(|(f, _)| f.rate == v.0.rate) {
            // derselbe Satz noch einmal: die vollstaendigere Angabe behalten
            Some(f) if !f.1 && v.1 => *f = v,
            Some(_) => {}
            None => found.push(v),
        }
    }
    if found.is_empty() {
        let Some(t) = total else { return Vec::new() };
        if let Some(c) = RE_INCL.captures(all) {
            let rate: f64 = c[1].replace(',', ".").parse().unwrap_or(-1.0);
            if (0.0..=27.0).contains(&rate) {
                let vat = r2(t * rate / (100.0 + rate));
                return vec![Vat { rate, net: r2(t - vat), vat }];
            }
        }
        if ["steuerfrei", "umsatzsteuerbefreit", "kleinunternehmer", "reverse charge", "steuerschuldnerschaft", "ohne ust", "ohne mwst"].iter().any(|k| all.contains(k)) {
            return vec![Vat { rate: 0.0, net: t, vat: 0.0 }];
        }
        return Vec::new();
    }
    // Netto, wo nur die Steuer da steht: ein Satz -> Gesamtbetrag minus Steuer, sonst aus dem Satz
    let single = found.len() == 1;
    found
        .into_iter()
        .map(|(mut v, known)| {
            if !known {
                v.net = match total {
                    Some(t) if single && t > v.vat => r2(t - v.vat),
                    _ => r2(v.vat * 100.0 / v.rate),
                };
            }
            v
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, dd).unwrap()
    }
    const TODAY: (i32, u32, u32) = (2026, 11, 10);
    fn run(text: &str, name: &str) -> Facts {
        analyze(text, name, false, d(TODAY.0, TODAY.1, TODAY.2))
    }

    #[test]
    fn invoice() {
        let t = "Musterwerk Beispiel GmbH · Hauptstraße 1 · 12345 Musterstadt\nRechnung Nr. 2024-0815\nRechnungsdatum: 12.03.2024\nKundennummer: 4711\n\n\
                 1     Ölfilter Premium           2       19,90 €\nNettobetrag: 103,74 €\nMwSt. 19 %: 19,71 €\nGesamtbetrag: 123,45 €\nZahlbar bis 26.03.2024 ohne Abzug.\n\u{c}\n\
                 Gewährleistung: 24 Monate ab Rechnungsdatum.";
        let f = run(t, "2024-03-12 Rechnung Musterwerk.pdf");
        assert_eq!(f.dtype, Some("invoice"));
        assert_eq!(f.date, Some(d(2024, 3, 12)));
        assert_eq!((f.amount, f.currency), (Some(123.45), Some("EUR")));
        assert_eq!(f.sender.as_deref(), Some("Musterwerk Beispiel GmbH"));
        assert_eq!(f.dues, vec![("pay", d(2024, 3, 26)), ("warranty", d(2026, 3, 12))]);
        assert_eq!(f.vat, vec![Vat { rate: 19.0, net: 103.74, vat: 19.71 }]);
    }

    #[test]
    fn vat() {
        let v = |t: &str| run(t, "beleg.jpg").vat;
        let x = |rate: f64, net: f64, vat: f64| Vat { rate, net, vat };
        // Netto und Steuer in einer Zeile (Kassenbon), nur die Steuer, Brutto und Steuer (Schweiz)
        assert_eq!(v("Kassenbon\nSUMME EUR\t34,97\nMwSt D 16,00%\t29,39\t4,70\nSteuernummer: DE12345"), vec![x(16.0, 29.39, 4.70)]);
        assert_eq!(v("Quittung\nTOTAL\t76,64 EUR\nMWST 16,00% A\t10,57 EUR\nNETTO\t66,07 EUR BRUTTO\t76,64 EUR"), vec![x(16.0, 66.07, 10.57)]);
        assert_eq!(v("Rech. Nr. 1\nTotal : CHF\t54.50\nIncl. 7.6% MwSt 54.50 CHF: 3.85"), vec![x(7.6, 50.65, 3.85)]);
        // Tabelle mit zwei Saetzen (Oesterreich)
        assert_eq!(
            v("Kassenbon\nSumme EUR 15,00\nMWST%  NETTO  MWST  BRUTTO\nA 20%  4,17  0,83  5,00\nB 10%  9,09  0,91  10,00"),
            vec![x(20.0, 4.17, 0.83), x(10.0, 9.09, 0.91)]
        );
        // nur „inkl. 20 % MwSt“, steuerfrei, nichts; Rabatt in Prozent und Steuernummer sind keine Steuer
        assert_eq!(v("Rechnung\nGesamtbetrag: 120,00 €\nBetrag enthält inkl. 20 % MwSt."), vec![x(20.0, 100.0, 20.0)]);
        assert_eq!(v("Rechnung\nGesamtbetrag: 80,00 €\nGemäß § 6 Abs. 1 Z 27 UStG steuerfrei (Kleinunternehmer)"), vec![x(0.0, 80.0, 0.0)]);
        assert!(v("Kassenbon\nSumme 7,80\nRabatt 10 % 0,78\nUID ATU12345678").is_empty());
    }

    #[test]
    fn receipt() {
        let t = "Bäckerei Sonnenschein\nAm Markt 7, 12345 Musterstadt\n2 x Brezel\t1,80\n1 x Bauernbrot\t4,20\nSUMME EUR\t7,80\nBar\t10,00\nRückgeld\t2,20\n15.04.2024 08:12";
        let f = run(t, "kassenzettel.jpg");
        assert_eq!(f.dtype, Some("receipt"));
        assert_eq!(f.date, Some(d(2024, 4, 15)));
        assert_eq!((f.amount, f.currency), (Some(7.8), Some("EUR")));
        assert_eq!(f.sender.as_deref(), Some("Bäckerei Sonnenschein"));
        assert!(f.dues.is_empty());
        // Gasthaus-Beleg (Schweiz, Punkt als Dezimalzeichen, Gesamt in CHF, Euro nur zur Info, Mail-Adresse unten)
        let t = "Berghotel Alpenblick\nPassstrasse 1\nRech. Nr. 1234\t30.07.2007/13:29:17\nBar\tTisch 7/01\n2xLatte Macchiato\t4.50 CHF 9.00\n\
                 1xSchnitzel à 22.00 CHF 22.00\nTotal : CHF\t31.00\nIncl. 7.6% MwSt 31.00 CHF: 2.19\nEntspricht in Euro 20.67 EUR\nEs bediente Sie: Team\n\
                 E-mail: info@alpenblick.example";
        let f = run(t, "IMG_1234.jpg");
        assert_eq!((f.dtype, f.date, f.amount, f.currency), (Some("receipt"), Some(d(2007, 7, 30)), Some(31.0), Some("CHF")));
        assert_eq!(f.sender.as_deref(), Some("Berghotel Alpenblick"));
    }

    #[test]
    fn warranty_and_contract() {
        let t = "Elektro Blitz KG · Ringstraße 5 · 54321 Beispielhausen\nGarantiekarte\nGerät: Waschmaschine\nKaufdatum: 01.02.2024\nGarantie: 2 Jahre ab Kaufdatum.\nSeriennummer\tSN-998877\nPreis\t549,00 €";
        let f = run(t, "garantie.docx");
        assert_eq!(f.dtype, Some("warranty"));
        assert_eq!(f.date, Some(d(2024, 2, 1)));
        assert_eq!(f.amount, Some(549.0));
        assert_eq!(f.sender.as_deref(), Some("Elektro Blitz KG"));
        assert_eq!(f.dues, vec![("warranty", d(2026, 2, 1))]);

        let t = "Mietvertrag\nVermieter: Hausverwaltung Beispiel & Söhne\nMiete:\t850,00 € monatlich\nDer Vertrag endet am  31.12.2025.\nKündigungsfrist: 3 Monate zum Vertragsende.";
        let f = run(t, "vertrag.odt");
        assert_eq!(f.dtype, Some("contract"));
        assert_eq!(f.date, None);
        assert_eq!((f.amount, f.currency), (Some(850.0), Some("EUR")));
        assert_eq!(f.sender.as_deref(), Some("Hausverwaltung Beispiel & Söhne"));
        assert_eq!(f.dues, vec![("end", d(2025, 12, 31)), ("cancel", d(2025, 9, 30))]);
    }

    #[test]
    fn misc() {
        // Bescheid mit Datum als Text, Geburtsdatum zaehlt nicht, Zahlungsziel relativ
        let t = "Finanzamt Musterstadt\nSteuerbescheid für 2023\nGeburtsdatum: 01.01.1980\nMusterstadt, den 5. März 2024\nNachzahlung: 1.234,56 EUR\nzahlbar innerhalb von 30 Tagen";
        let f = run(t, "scan0001.pdf");
        assert_eq!(f.dtype, Some("authority"));
        assert_eq!(f.date, Some(d(2024, 3, 5)));
        assert_eq!(f.amount, Some(1234.56));
        assert_eq!(f.sender.as_deref(), Some("Finanzamt Musterstadt"));
        assert_eq!(f.dues, vec![("pay", d(2024, 4, 4))]);
        // HU als Monat/Jahr, englisches Datum, Dollar
        let f = run("Prüfbericht Hauptuntersuchung\nKennzeichen: XX-YY 123\nNächste HU: 03/2026", "hu.pdf");
        assert_eq!(f.dtype, Some("vehicle"));
        assert_eq!(f.dues, vec![("end", d(2026, 3, 31))]);
        let f = run("ACME Inc.\nInvoice\nInvoice date: March 12, 2024\nTotal due: $1,234.50", "x.pdf");
        assert_eq!((f.dtype, f.date, f.amount, f.currency), (Some("invoice"), Some(d(2024, 3, 12)), Some(1234.5), Some("USD")));
        assert_eq!(f.sender.as_deref(), Some("ACME Inc."));
        // Tabellen: nur Art/Absender; nichts Erkennbares: nichts
        assert_eq!(analyze("Datum\tPosten\n05.01.2024\tHeizöl\t1234,5", "haushaltsbuch.xlsx", true, d(2026, 1, 1)).date, None);
        assert_eq!(run("Steuerberater anrufen", "notiz.docx"), Facts::default());
        assert_eq!(amounts_in("am 12.03.2024 um 19,5 % von 1.234,56 und 9.99"), vec![(28, 1234.56), (41, 9.99)]);
    }
}
