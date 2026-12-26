// Anmeldung der Browser-Oberflaeche (0.4: mehrere Konten). Ein Konto = eine Person: Name + Passwort (argon2),
// Rolle Verwalter oder Mitglied, Samba-Name (abgeleitet, fuer die Freigaben). Sitzung als Cookie (HttpOnly,
// SameSite=Strict) und gehoert einem Konto. Das erste Konto (Verwalter) setzt man mit einem Einrichtungs-Code, den
// der Server beim Start ins Terminal/Protokoll schreibt. Nach 5 Fehlversuchen je Adresse 60 s Sperre.
//
// Datei server-auth.json: { accounts: [...], next } – dazu oben user/hash des ersten Verwalters, damit die Datei
// auch fuer 0.3 lesbar bleibt. Eine Datei aus 0.3 ({user, hash}) wird beim Laden zum Verwalter Nr. 1.
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const FILE: &str = "server-auth.json";
const SESS_FILE: &str = "server-sessions.json";
const SESSION: Duration = Duration::from_secs(30 * 24 * 3600);
const MAX_FAILS: u32 = 5;
const LOCK: Duration = Duration::from_secs(60);

/// Mindestlänge des Passworts (Pflicht). Mehr ist empfohlen – die Anzeige unter dem Feld zeigt, was ein starkes
/// Passwort ausmacht (mind. 10 Zeichen, Groß- und Kleinbuchstaben, Zahl, Sonderzeichen), zwingt aber nicht dazu.
pub const MIN_PASS: usize = 6;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Member,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Account {
    id: i64,
    user: String,
    hash: String,
    role: Role,
    /// Name fuer Samba (klein, ohne Sonderzeichen, eindeutig)
    #[serde(default)]
    smb: String,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    created: i64,
    /// Samba-Passwort gesetzt (Konten aus 0.3: erst beim naechsten Anmelden)
    #[serde(default)]
    smb_ok: bool,
}

/// Was die Oberflaeche und der Rest des Servers ueber ein Konto wissen (ohne Hash)
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Info {
    pub id: i64,
    pub user: String,
    pub role: Role,
    pub smb: String,
    pub disabled: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct FileFmt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
    #[serde(default)]
    accounts: Vec<Account>,
    #[serde(default)]
    next: i64,
}

pub struct Auth {
    file: PathBuf,
    accounts: Mutex<(Vec<Account>, i64)>,
    /// Einrichtungs-Code (nur solange es kein Konto gibt)
    pub setup_code: Mutex<Option<String>>,
    /// Sitzung -> (Konto, Beginn)
    /// Sitzungen: blake3(Sitzungskennung) -> (Konto, Beginn ms). Auf der Platte (server-sessions.json, nur die Hashes),
    /// damit ein Neustart bzw. Update des Servers niemanden abmeldet (M05)
    sessions: Mutex<HashMap<String, (i64, u64)>>,
    sess_file: PathBuf,
    fails: Mutex<HashMap<String, (u32, Instant)>>,
}

/// Sitzungskennung nur als Hash speichern (die Datei verrät keine gültige Sitzung)
pub(crate) fn skey(sid: &str) -> String {
    blake3::hash(sid.as_bytes()).to_hex().to_string()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub(crate) fn random_hex(n: usize) -> String {
    uf_core::syncwire::new_key()[..n].iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_pass(pass: &str) -> Result<String, String> {
    let salt = SaltString::encode_b64(&uf_core::syncwire::new_key()[..16]).map_err(|e| e.to_string())?;
    Ok(Argon2::default().hash_password(pass.as_bytes(), &salt).map_err(|e| e.to_string())?.to_string())
}

fn verify(hash: &str, pass: &str) -> bool {
    PasswordHash::new(hash).map(|h| Argon2::default().verify_password(pass.as_bytes(), &h).is_ok()).unwrap_or(false)
}

/// Samba-/Linux-tauglicher Name aus dem Anzeigenamen: klein, a–z 0–9 . _ -, Umlaute umschreiben, hoechstens 30
pub fn smb_name(user: &str) -> String {
    let mut s = String::new();
    for c in user.trim().to_lowercase().chars() {
        match c {
            'a'..='z' | '0'..='9' | '.' | '_' | '-' => s.push(c),
            'ä' => s.push_str("ae"),
            'ö' => s.push_str("oe"),
            'ü' => s.push_str("ue"),
            'ß' => s.push_str("ss"),
            'à' | 'á' | 'â' | 'ã' | 'å' => s.push('a'),
            'è' | 'é' | 'ê' | 'ë' => s.push('e'),
            'ì' | 'í' | 'î' | 'ï' => s.push('i'),
            'ò' | 'ó' | 'ô' | 'õ' => s.push('o'),
            'ù' | 'ú' | 'û' => s.push('u'),
            'ç' => s.push('c'),
            'ñ' => s.push('n'),
            _ => {
                if !s.ends_with('-') && !s.is_empty() {
                    s.push('-');
                }
            }
        }
    }
    let s: String = s.trim_matches(|c| c == '-' || c == '.').chars().take(30).collect();
    // Linux-Namen beginnen mit einem Buchstaben; reservierte Namen meiden
    let s = if s.is_empty() || !s.starts_with(|c: char| c.is_ascii_lowercase()) { format!("u{s}") } else { s };
    if ["root", "nobody", "unforget", "daemon", "bin", "sys", "admin", "guest"].contains(&s.as_str()) {
        format!("{s}-uf")
    } else {
        s
    }
}

fn info(a: &Account) -> Info {
    Info { id: a.id, user: a.user.clone(), role: a.role.clone(), smb: a.smb.clone(), disabled: a.disabled }
}

impl Auth {
    pub fn load(data: &Path) -> Auth {
        let file = data.join(FILE);
        let f: FileFmt = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut accounts = f.accounts;
        // Datei aus 0.3: ein Konto -> Verwalter Nr. 1
        if accounts.is_empty() {
            if let (Some(user), Some(hash)) = (f.user, f.hash) {
                accounts.push(Account { id: 1, smb: smb_name(&user), user, hash, role: Role::Admin, disabled: false, created: 0, smb_ok: false });
            }
        }
        let next = f.next.max(accounts.iter().map(|a| a.id).max().unwrap_or(0) + 1);
        let setup_code = if accounts.is_empty() {
            // gut abzutippen: 8 Zeichen ohne Verwechsler
            let alphabet: Vec<char> = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789".chars().collect();
            Some(uf_core::syncwire::new_key()[..8].iter().map(|b| alphabet[*b as usize % alphabet.len()]).collect())
        } else {
            None
        };
        let sess_file = data.join(SESS_FILE);
        let mut sessions: HashMap<String, (i64, u64)> = std::fs::read(&sess_file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        sessions.retain(|_, (_, t)| now_ms().saturating_sub(*t) < SESSION.as_millis() as u64);
        Auth { file, accounts: Mutex::new((accounts, next)), setup_code: Mutex::new(setup_code), sessions: Mutex::new(sessions), sess_file, fails: Mutex::new(HashMap::new()) }
    }

    pub fn has_account(&self) -> bool {
        !self.accounts.lock().0.is_empty()
    }

    pub(crate) fn locked(&self, ip: &str) -> bool {
        let f = self.fails.lock();
        matches!(f.get(ip), Some((n, t)) if *n >= MAX_FAILS && t.elapsed() < LOCK)
    }
    pub(crate) fn fail(&self, ip: &str) {
        let mut f = self.fails.lock();
        let e = f.entry(ip.to_string()).or_insert((0, Instant::now()));
        if e.1.elapsed() >= LOCK {
            *e = (0, Instant::now());
        }
        e.0 += 1;
        e.1 = Instant::now();
    }

    /// Sitzungen auf die Platte (zweite Datei, dann umbenennen); Fehler: nur im Speicher weiter
    fn save_sessions(&self) {
        let body = serde_json::to_vec(&*self.sessions.lock()).unwrap_or_default();
        let tmp = self.sess_file.with_extension("json.neu");
        if std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, &self.sess_file)).is_err() {
            uf_core::uflog!("server", "Sitzungen nicht gespeichert");
        }
    }

    /// 1.4 Fernseher: Sitzung verlängern, solange er benutzt wird (höchstens einmal am Tag auf die Platte)
    pub(crate) fn renew(&self, sid: &str) {
        let changed = match self.sessions.lock().get_mut(&skey(sid)) {
            Some((_, t)) if now_ms().saturating_sub(*t) > 24 * 3600 * 1000 => {
                *t = now_ms();
                true
            }
            _ => false,
        };
        if changed {
            self.save_sessions();
        }
    }

    /// 1.4: gibt es die Sitzung (nach Hash) noch? – für die Liste der Fernseher
    pub(crate) fn has_key(&self, key: &str) -> bool {
        self.sessions.lock().get(key).is_some_and(|(_, t)| now_ms().saturating_sub(*t) < SESSION.as_millis() as u64)
    }

    /// 1.4: Sitzung (nach Hash) beenden – Fernseher abmelden
    pub(crate) fn end_key(&self, key: &str) {
        self.sessions.lock().remove(key);
        self.save_sessions();
    }

    pub(crate) fn new_session(&self, account: i64) -> String {
        let id = random_hex(24);
        {
            let mut s = self.sessions.lock();
            s.retain(|_, (_, t)| now_ms().saturating_sub(*t) < SESSION.as_millis() as u64);
            s.insert(skey(&id), (account, now_ms()));
        }
        self.save_sessions();
        id
    }

    /// Alle Konten speichern: erst in eine zweite Datei, dann umbenennen (bei einem Abbruch bleibt die alte gueltig)
    fn save(&self, accs: &[Account], next: i64) -> Result<(), String> {
        let first = accs.iter().find(|a| a.role == Role::Admin && !a.disabled);
        let f = FileFmt { user: first.map(|a| a.user.clone()), hash: first.map(|a| a.hash.clone()), accounts: accs.to_vec(), next };
        let tmp = self.file.with_extension("json.neu");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&f).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.file).map_err(|e| e.to_string())
    }

    /// Aenderung an den Konten: f bekommt die Liste; danach speichern (bei Fehler bleibt alles wie vorher)
    fn change<T>(&self, f: impl FnOnce(&mut Vec<Account>, &mut i64) -> Result<T, String>) -> Result<T, String> {
        let mut g = self.accounts.lock();
        let (mut accs, mut next) = (g.0.clone(), g.1);
        let r = f(&mut accs, &mut next)?;
        self.save(&accs, next)?;
        *g = (accs, next);
        Ok(r)
    }

    fn check_name(accs: &[Account], user: &str, except: Option<i64>) -> Result<String, String> {
        let u = user.trim();
        if u.is_empty() || u.chars().count() > 60 {
            return Err("Name angeben (höchstens 60 Zeichen).".into());
        }
        if accs.iter().any(|a| Some(a.id) != except && a.user.to_lowercase() == u.to_lowercase()) {
            return Err("Den Namen gibt es schon.".into());
        }
        Ok(u.to_string())
    }

    fn unique_smb(accs: &[Account], user: &str, except: Option<i64>) -> String {
        let base = smb_name(user);
        let mut s = base.clone();
        let mut n = 2;
        while accs.iter().any(|a| Some(a.id) != except && a.smb == s) {
            s = format!("{base}{n}");
            n += 1;
        }
        s
    }

    /// Erstes Konto anlegen (mit Einrichtungs-Code): Verwalter. Liefert die Sitzung.
    pub fn setup(&self, ip: &str, code: &str, user: &str, pass: &str) -> Result<String, String> {
        if self.locked(ip) {
            return Err("Zu viele Versuche – bitte eine Minute warten.".into());
        }
        if self.has_account() {
            return Err("Es gibt schon ein Konto.".into());
        }
        let ok = self.setup_code.lock().as_deref().is_some_and(|c| c.eq_ignore_ascii_case(code.trim()));
        if !ok {
            self.fail(ip);
            return Err("Einrichtungs-Code falsch.".into());
        }
        if user.trim().is_empty() || pass.chars().count() < MIN_PASS {
            return Err("Name angeben und ein Passwort mit mindestens 6 Zeichen wählen.".into());
        }
        let id = self.create(user, pass, Role::Admin)?;
        *self.setup_code.lock() = None;
        Ok(self.new_session(id))
    }

    pub fn login(&self, ip: &str, user: &str, pass: &str) -> Result<String, String> {
        if self.locked(ip) {
            return Err("Zu viele Versuche – bitte eine Minute warten.".into());
        }
        if !self.has_account() {
            return Err("Noch kein Konto – zuerst einrichten.".into());
        }
        let u = user.trim().to_lowercase();
        let acc = self.accounts.lock().0.iter().find(|a| a.user.to_lowercase() == u || a.smb == u).cloned();
        // gleich viel Rechenzeit, ob es den Namen gibt oder nicht
        let ok = match &acc {
            Some(a) => verify(&a.hash, pass) && !a.disabled,
            None => {
                static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
                let _ = verify(DUMMY.get_or_init(|| hash_pass("unforget-dummy").unwrap_or_default()), pass);
                false
            }
        };
        if !ok {
            self.fail(ip);
            return Err("Name oder Passwort falsch.".into());
        }
        self.fails.lock().remove(ip);
        Ok(self.new_session(acc.unwrap().id))
    }

    pub fn logout(&self, sid: &str) {
        self.sessions.lock().remove(&skey(sid));
        self.save_sessions();
    }

    /// Überall abmelden: alle Sitzungen dieses Kontos beenden, nur die eigene (keep) bleibt
    pub fn logout_others(&self, keep: &str) {
        let keep = skey(keep);
        let Some(me) = self.sessions.lock().get(&keep).map(|x| x.0) else { return };
        self.sessions.lock().retain(|k, (a, _)| *k == keep || *a != me);
        self.save_sessions();
    }

    /// Konto der Sitzung (gesperrte/geloeschte Konten: keins)
    pub fn session(&self, sid: Option<&str>) -> Option<Info> {
        let sid = sid?;
        let acc = match self.sessions.lock().get(&skey(sid)) {
            Some((a, t)) if now_ms().saturating_sub(*t) < SESSION.as_millis() as u64 => *a,
            _ => return None,
        };
        self.accounts.lock().0.iter().find(|a| a.id == acc && !a.disabled).map(info)
    }

    #[cfg(test)]
    pub fn valid(&self, sid: Option<&str>) -> bool {
        self.session(sid).is_some()
    }

    pub fn get(&self, id: i64) -> Option<Info> {
        self.accounts.lock().0.iter().find(|a| a.id == id).map(info)
    }

    pub fn list(&self) -> Vec<Info> {
        let mut v: Vec<Info> = self.accounts.lock().0.iter().map(info).collect();
        v.sort_by_key(|a| a.user.to_lowercase());
        v
    }

    /// Mehr als ein Konto? (dann gilt der Sichtbereich je Konto; mit einem Konto alles wie in 0.3)
    pub fn multi(&self) -> bool {
        self.accounts.lock().0.len() > 1
    }

    fn check_pass_of(&self, ip: &str, id: i64, pass: &str) -> Result<(), String> {
        if self.locked(ip) {
            return Err("Zu viele Versuche – bitte eine Minute warten.".into());
        }
        let hash = self.accounts.lock().0.iter().find(|a| a.id == id).map(|a| a.hash.clone()).ok_or("Konto nicht gefunden.")?;
        if !verify(&hash, pass) {
            self.fail(ip);
            return Err("Passwort falsch.".into());
        }
        Ok(())
    }

    /// Eigenen Namen ändern (mit dem aktuellen Passwort bestätigt). Der Samba-Name bleibt (sonst ginge die
    /// Verbindung im Explorer verloren).
    pub fn change_name(&self, ip: &str, me: i64, pass: &str, user: &str) -> Result<(), String> {
        self.check_pass_of(ip, me, pass)?;
        self.change(|accs, _| {
            let u = Self::check_name(accs, user, Some(me))?;
            accs.iter_mut().find(|a| a.id == me).ok_or("Konto nicht gefunden.")?.user = u;
            Ok(())
        })
    }

    /// 0.4.2 Konto umbenennen (Verwalter, auch das eigene): Anzeige-/Anmeldename UND Explorer-Name (Samba) wechseln.
    /// Sitzungen, Rechte, Handys und eigene Freigabe hängen an der Nummer und bleiben. Der Name muss frei sein (auch als
    /// Explorer-Name eines anderen Kontos) und einen gültigen Samba-Namen ergeben.
    /// Liefert (alter Name, alter Samba-Name, neuer Samba-Name); hat sich der Samba-Name geändert, gilt das
    /// Samba-Passwort als offen (smb_ok = false), bis es neu gesetzt ist.
    pub fn rename(&self, id: i64, user: &str) -> Result<(String, String, String), String> {
        self.change(|accs, _| {
            let u = Self::check_name(accs, user, Some(id))?;
            if accs.iter().any(|a| a.id != id && a.smb == u.to_lowercase()) {
                return Err("Den Namen gibt es schon.".into());
            }
            let base = smb_name(&u);
            if !crate::samba_conf::valid_user(&base) {
                return Err("Aus diesem Namen entsteht kein gültiger Anmeldename für den Windows-Explorer – bitte mit einem Buchstaben beginnen.".into());
            }
            let smb = Self::unique_smb(accs, &u, Some(id));
            if accs.iter().any(|a| a.id == id && a.smb != smb) {
                crate::samba::name_free(&smb)?;
            }
            let a = accs.iter_mut().find(|a| a.id == id).ok_or("Benutzer nicht gefunden.")?;
            let old = (a.user.clone(), a.smb.clone());
            a.user = u;
            if a.smb != smb {
                a.smb = smb.clone();
                a.smb_ok = false;
            }
            Ok((old.0, old.1, smb))
        })
    }

    /// 1.2 Aufräumen beim Start: Konten ohne Samba-Passwort, deren Explorer-Name ein Systemname ist (aus 1.1, z. B.
    /// „backup“ – Samba lehnte den Benutzer ab, das Konto blieb halb), bekommen einen freien Namen „<name>-uf“. Nichts
    /// wird gelöscht; das Samba-Passwort setzt die nächste Anmeldung (samba::after_login). Liefert (alt, neu).
    pub fn repair_smb(&self, taken: impl Fn(&str) -> bool) -> Vec<(String, String)> {
        let mut out = vec![];
        let r = self.change(|accs, _| {
            for i in 0..accs.len() {
                if accs[i].smb_ok || !taken(&accs[i].smb) {
                    continue;
                }
                let base = format!("{}-uf", accs[i].smb);
                let (mut s, mut n) = (base.clone(), 2);
                while accs.iter().any(|a| a.smb == s) || taken(&s) {
                    s = format!("{base}{n}");
                    n += 1;
                }
                out.push((accs[i].smb.clone(), s.clone()));
                accs[i].smb = s;
            }
            // nichts zu tun: nicht speichern
            if out.is_empty() { Err(String::new()) } else { Ok(()) }
        });
        if r.is_err() { vec![] } else { out }
    }

    /// Passwort eines Kontos prüfen (mit Sperre bei zu vielen Versuchen), z. B. fürs Samba-Konto beim Umbenennen
    pub fn check_pass(&self, ip: &str, id: i64, pass: &str) -> Result<(), String> {
        self.check_pass_of(ip, id, pass)
    }

    /// Eigenes Passwort ändern (altes Passwort nötig, neues mindestens 6 Zeichen). Andere Sitzungen werden beendet.
    pub fn change_pass(&self, ip: &str, me: i64, old: &str, new: &str, keep: &str) -> Result<(), String> {
        self.check_pass_of(ip, me, old)?;
        self.set_pass(me, new)?;
        self.logout_others(keep);
        Ok(())
    }

    fn set_pass(&self, id: i64, new: &str) -> Result<(), String> {
        if new.chars().count() < MIN_PASS {
            return Err("Das Passwort braucht mindestens 6 Zeichen.".into());
        }
        let hash = hash_pass(new)?;
        self.change(|accs, _| {
            let a = accs.iter_mut().find(|a| a.id == id).ok_or("Konto nicht gefunden.")?;
            a.hash = hash;
            // Samba bekommt das neue Passwort gleich danach (samba::set_pass); bis dahin gilt es als offen
            a.smb_ok = false;
            Ok(())
        })
    }

    /// Samba-Passwort gesetzt?
    pub fn smb_ok(&self, id: i64) -> bool {
        self.accounts.lock().0.iter().any(|a| a.id == id && a.smb_ok)
    }

    pub fn mark_smb(&self, id: i64) {
        let _ = self.change(|accs, _| {
            if let Some(a) = accs.iter_mut().find(|a| a.id == id) {
                a.smb_ok = true;
            }
            Ok(())
        });
    }

    // ---------- Verwalter: Konten verwalten ----------
    pub fn create(&self, user: &str, pass: &str, role: Role) -> Result<i64, String> {
        if pass.chars().count() < MIN_PASS {
            return Err("Das Passwort braucht mindestens 6 Zeichen.".into());
        }
        let hash = hash_pass(pass)?;
        self.change(|accs, next| {
            let u = Self::check_name(accs, user, None)?;
            let id = *next;
            *next += 1;
            let smb = Self::unique_smb(accs, &u, None);
            // 1.2: Systemname (backup, mail …) ablehnen, bevor das Konto entsteht
            crate::samba::name_free(&smb)?;
            accs.push(Account { id, user: u, hash, role, smb, disabled: false, created: uf_core::db::now_ms(), smb_ok: false });
            Ok(id)
        })
    }

    /// Passwort eines Kontos neu setzen (Verwalter); seine Sitzungen enden
    pub fn reset_pass(&self, id: i64, new: &str) -> Result<(), String> {
        self.set_pass(id, new)?;
        self.sessions.lock().retain(|_, (a, _)| *a != id);
        self.save_sessions();
        Ok(())
    }

    /// Name, Rolle, gesperrt (Verwalter). Der letzte aktive Verwalter bleibt Verwalter und aktiv.
    pub fn update(&self, id: i64, user: Option<&str>, role: Option<Role>, disabled: Option<bool>) -> Result<(), String> {
        self.change(|accs, _| {
            let u = match user {
                Some(u) => Some(Self::check_name(accs, u, Some(id))?),
                None => None,
            };
            let a = accs.iter_mut().find(|a| a.id == id).ok_or("Benutzer nicht gefunden.")?;
            if let Some(u) = u {
                a.user = u;
            }
            if let Some(r) = role {
                a.role = r;
            }
            if let Some(d) = disabled {
                a.disabled = d;
            }
            if !accs.iter().any(|a| a.role == Role::Admin && !a.disabled) {
                return Err("Es muss mindestens einen aktiven Verwalter geben.".into());
            }
            Ok(())
        })?;
        if disabled == Some(true) {
            self.sessions.lock().retain(|_, (a, _)| *a != id);
        self.save_sessions();
        }
        Ok(())
    }

    /// Konto loeschen (Verwalter, nicht sich selbst, nicht den letzten Verwalter)
    pub fn delete(&self, me: i64, id: i64) -> Result<Info, String> {
        if me == id {
            return Err("Du kannst dich nicht selbst löschen.".into());
        }
        let gone = self.change(|accs, _| {
            let i = accs.iter().position(|a| a.id == id).ok_or("Benutzer nicht gefunden.")?;
            let a = accs.remove(i);
            if !accs.iter().any(|a| a.role == Role::Admin && !a.disabled) {
                return Err("Es muss mindestens einen aktiven Verwalter geben.".into());
            }
            Ok(info(&a))
        })?;
        self.sessions.lock().retain(|_, (a, _)| *a != id);
        self.save_sessions();
        Ok(gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("uf-auth-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// M05: Sitzungen überstehen einen Neustart; abgemeldet bleibt abgemeldet; auf der Platte nur Hashes
    #[test]
    fn sessions_survive_restart() {
        let dir = tmp("sess");
        let a = Auth::load(&dir);
        let code = a.setup_code.lock().clone().unwrap();
        let sid = a.setup("1.1.1.1", &code, "anna", "erstes-passwort").unwrap();
        let gone = a.login("1.1.1.2", "anna", "erstes-passwort").unwrap();
        a.logout(&gone);
        drop(a);
        let raw = std::fs::read_to_string(dir.join(SESS_FILE)).unwrap();
        assert!(!raw.contains(&sid), "Kennung nicht im Klartext");
        let b = Auth::load(&dir);
        assert_eq!(b.session(Some(&sid)).map(|i| i.user), Some("anna".into()), "nach Neustart angemeldet");
        assert!(b.session(Some(&gone)).is_none(), "abgemeldet bleibt abgemeldet");
        assert!(b.session(Some("falsch")).is_none());
    }

    #[test]
    fn change_name_and_pass() {
        let dir = tmp("chg");
        let a = Auth::load(&dir);
        let code = a.setup_code.lock().clone().unwrap();
        let sid = a.setup("1.1.1.1", &code, "anna", "erstes-passwort").unwrap();
        let me = a.session(Some(&sid)).unwrap().id;
        let other = a.login("1.1.1.2", "anna", "erstes-passwort").unwrap();
        // falsches altes Passwort: nichts ändert sich
        assert!(a.change_pass("1.1.1.1", me, "falsch", "neues-passwort-1", &sid).is_err());
        assert!(a.change_name("1.1.1.1", me, "falsch", "berta").is_err());
        // zu kurzes neues Passwort
        assert!(a.change_pass("1.1.1.1", me, "erstes-passwort", "kurz", &sid).is_err());
        a.change_name("1.1.1.1", me, "erstes-passwort", " berta ").unwrap();
        assert_eq!(a.get(me).unwrap().user, "berta");
        assert_eq!(a.get(me).unwrap().smb, "anna", "Samba-Name bleibt");
        a.change_pass("1.1.1.1", me, "erstes-passwort", "neues-passwort-1", &sid).unwrap();
        // eigene Sitzung bleibt, die andere ist beendet
        assert!(a.valid(Some(&sid)));
        assert!(!a.valid(Some(&other)));
        // altes Passwort und alter Name gehen nicht mehr, die neuen schon – auch nach einem Neustart
        assert!(a.login("1.1.1.3", "anna", "erstes-passwort").is_err());
        assert!(a.login("1.1.1.3", "berta", "erstes-passwort").is_err());
        let b = Auth::load(&dir);
        assert!(b.login("1.1.1.4", "berta", "neues-passwort-1").is_ok());
        assert!(b.login("1.1.1.4", "anna", "neues-passwort-1").is_ok(), "auch mit dem Samba-Namen");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.4.2 Umbenennen durch den Verwalter: Anmelde- und Samba-Name wechseln, Sitzungen bleiben, alter Name geht nicht mehr
    #[test]
    fn rename_account() {
        let dir = tmp("ren");
        let a = Auth::load(&dir);
        let code = a.setup_code.lock().clone().unwrap();
        let sid = a.setup("1.1.1.1", &code, "Verwalter", "verwalter-pw-1").unwrap();
        let anna = a.create("Anna", "anna-pw-12", Role::Member).unwrap();
        let ben = a.create("Ben", "ben-pw-123", Role::Member).unwrap();
        let s_anna = a.login("1.1.1.2", "anna", "anna-pw-12").unwrap();
        // vergeben (Anzeige- oder Explorer-Name eines anderen) bzw. kein gültiger Samba-Name
        assert_eq!(a.rename(anna, "ben").unwrap_err(), "Den Namen gibt es schon.");
        assert_eq!(a.rename(anna, "BEN").unwrap_err(), "Den Namen gibt es schon.");
        assert!(a.rename(anna, "   ").is_err());
        // Namen ohne Buchstaben am Anfang bekommen einen gültigen Explorer-Namen (smb_name ergänzt) – Prüfung greift nie fälschlich
        assert!(crate::samba_conf::valid_user(&smb_name("2. Konto")));
        // umbenennen: Samba-Name neu, Passwort dafür offen; Sitzung bleibt
        let (old, old_smb, new_smb) = a.rename(anna, "Anna Maria").unwrap();
        assert_eq!((old.as_str(), old_smb.as_str(), new_smb.as_str()), ("Anna", "anna", "anna-maria"));
        assert_eq!(a.get(anna).unwrap().smb, "anna-maria");
        assert!(!a.smb_ok(anna));
        assert!(a.valid(Some(&s_anna)), "Sitzung bleibt");
        assert!(a.valid(Some(&sid)));
        // neuer Name (Anzeige und Explorer-Name) geht, der alte nicht mehr – auch nach Neustart
        let b = Auth::load(&dir);
        assert!(b.login("1.1.1.3", "anna maria", "anna-pw-12").is_ok());
        assert!(b.login("1.1.1.3", "anna-maria", "anna-pw-12").is_ok());
        assert!(b.login("1.1.1.4", "anna", "anna-pw-12").is_err());
        // eigenes Konto (Verwalter) geht auch; gleicher Name in anderer Schreibweise nur für sich selbst
        assert!(a.rename(1, "verwalter").is_ok());
        assert_eq!(a.get(ben).unwrap().smb, "ben", "andere unberührt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 1.2: Systemnamen (backup, mail …) werden abgelehnt, bevor ein Konto entsteht; halbe Konten aus 1.1 bekommen
    /// beim Start einen freien Explorer-Namen – keins wird gelöscht
    #[test]
    fn system_names_rejected_and_repaired() {
        let dir = tmp("sys");
        let a = Auth::load(&dir);
        let code = a.setup_code.lock().clone().unwrap();
        a.setup("1.1.1.1", &code, "Verwalter", "verwalter-pw-1").unwrap();
        for n in ["backup", "Backup", "mail", "www-data", "systemd-network", "users"] {
            let e = a.create(n, "passwort-12", Role::Member).unwrap_err();
            assert!(e.contains("Systemname"), "{n}: {e}");
        }
        assert_eq!(a.list().len(), 1, "kein halbes Konto");
        // alte Ausweichnamen bleiben (admin → admin-uf); normale Namen gehen
        assert_eq!(a.get(a.create("Admin", "passwort-12", Role::Member).unwrap()).unwrap().smb, "admin-uf");
        let anna = a.create("Anna", "passwort-12", Role::Member).unwrap();
        assert!(a.rename(anna, "Backup").unwrap_err().contains("Systemname"));
        assert_eq!(a.get(anna).unwrap().user, "Anna", "unverändert");

        // 1.1-Stand nachstellen: Konto „backup“ ohne Samba-Passwort, eins mit gesetztem Passwort bleibt
        a.change(|accs, _| {
            accs.iter_mut().find(|x| x.id == anna).unwrap().smb = "backup".into();
            Ok(())
        })
        .unwrap();
        let taken = |s: &str| crate::samba::name_taken(s).unwrap();
        assert_eq!(a.repair_smb(taken), vec![("backup".to_string(), "backup-uf".to_string())]);
        assert_eq!(Auth::load(&dir).get(anna).unwrap().smb, "backup-uf", "gespeichert");
        assert!(a.repair_smb(taken).is_empty(), "zweiter Start: nichts mehr");
        a.change(|accs, _| {
            let x = accs.iter_mut().find(|x| x.id == anna).unwrap();
            x.smb = "mail".into();
            x.smb_ok = true;
            Ok(())
        })
        .unwrap();
        assert!(a.repair_smb(taken).is_empty(), "funktionierendes Samba-Konto bleibt, wie es ist");
        assert_eq!(a.list().len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn setup_login_lock() {
        let dir = tmp("lock");
        let a = Auth::load(&dir);
        let code = a.setup_code.lock().clone().unwrap();
        assert!(a.setup("1.2.3.4", "FALSCH", "ich", "geheimgeheim").is_err());
        assert!(a.setup("1.2.3.4", &code, "ich", "kurz5").is_err(), "Passwort zu kurz (5 Zeichen)");
        let s = a.setup("1.2.3.4", &code, "ich", "geheimgeheim").unwrap();
        assert!(a.valid(Some(&s)) && !a.valid(Some("x")) && !a.valid(None));
        assert_eq!(a.session(Some(&s)).unwrap().role, Role::Admin);
        // gespeichert nur als Hash; neu geladen: Anmeldung geht, kein Einrichtungs-Code mehr
        let raw = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!raw.contains("geheimgeheim") && raw.contains("argon2"));
        let b = Auth::load(&dir);
        assert!(b.setup_code.lock().is_none());
        assert!(b.login("5.6.7.8", "ich", "geheimgeheim").is_ok());
        // 5 Fehlversuche: auch das richtige Passwort wird kurz abgelehnt
        for _ in 0..5 {
            assert!(b.login("9.9.9.9", "ich", "falsch").is_err());
        }
        assert!(b.login("9.9.9.9", "ich", "geheimgeheim").is_err());
        assert!(b.login("5.6.7.8", "ich", "geheimgeheim").is_ok(), "andere Adresse nicht gesperrt");
    }

    /// Datei aus 0.3 ({user, hash}) -> Verwalter Nr. 1; die neue Datei bleibt fuer 0.3 lesbar (user/hash oben)
    #[test]
    fn from_03() {
        let dir = tmp("03");
        let hash = hash_pass("altes-passwort").unwrap();
        std::fs::write(dir.join(FILE), serde_json::json!({ "user": "Michael", "hash": hash }).to_string()).unwrap();
        let a = Auth::load(&dir);
        assert!(a.setup_code.lock().is_none());
        let s = a.login("1.1.1.1", "michael", "altes-passwort").unwrap();
        let me = a.session(Some(&s)).unwrap();
        assert_eq!((me.id, me.role.clone(), me.smb.as_str()), (1, Role::Admin, "michael"));
        assert!(!a.multi());
        let id = a.create("Anna Müller", "anna-pass", Role::Member).unwrap();
        assert_eq!(id, 2);
        assert!(a.multi());
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(FILE)).unwrap()).unwrap();
        assert_eq!(raw["user"], "Michael", "0.3 liest weiter den Verwalter");
        assert_eq!(raw["accounts"].as_array().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Verwalter legt an, sperrt, setzt zurueck, loescht; letzter Verwalter bleibt; Namen eindeutig; Samba-Namen
    #[test]
    fn manage_accounts() {
        let dir = tmp("mgr");
        let a = Auth::load(&dir);
        let code = a.setup_code.lock().clone().unwrap();
        let s0 = a.setup("1.1.1.1", &code, "Michael", "verwalter-1").unwrap();
        let admin = a.session(Some(&s0)).unwrap().id;
        let anna = a.create("Anna Müller", "anna-pass", Role::Member).unwrap();
        assert!(a.create("anna müller", "xxxxxx", Role::Member).is_err(), "Name doppelt (gross/klein egal)");
        assert!(a.create("Ben", "kurz", Role::Member).is_err());
        let ben = a.create("Ben!", "ben-pass", Role::Member).unwrap();
        assert_eq!(a.get(anna).unwrap().smb, "anna-mueller");
        assert_eq!(a.get(ben).unwrap().smb, "ben");
        let ben2 = a.create("ben.", "ben-pass", Role::Member).unwrap();
        assert_eq!(a.get(ben2).unwrap().smb, "ben2", "Samba-Name eindeutig");
        let sa = a.login("2.2.2.2", "Anna Müller", "anna-pass").unwrap();
        assert_eq!(a.session(Some(&sa)).unwrap().role, Role::Member);
        // sperren beendet die Sitzung, Anmeldung geht nicht mehr
        a.update(anna, None, None, Some(true)).unwrap();
        assert!(a.session(Some(&sa)).is_none());
        assert!(a.login("2.2.2.3", "Anna Müller", "anna-pass").is_err());
        a.update(anna, None, None, Some(false)).unwrap();
        // Passwort zuruecksetzen
        a.reset_pass(anna, "neu-anna").unwrap();
        assert!(a.login("2.2.2.4", "Anna Müller", "neu-anna").is_ok());
        // letzter Verwalter: nicht herabstufen, nicht sperren, nicht selbst loeschen
        assert!(a.update(admin, None, Some(Role::Member), None).is_err());
        assert!(a.update(admin, None, None, Some(true)).is_err());
        assert!(a.delete(admin, admin).is_err());
        assert_eq!(a.get(admin).unwrap().role, Role::Admin, "nach Fehler unveraendert");
        // zweiter Verwalter: dann geht es
        a.update(anna, None, Some(Role::Admin), None).unwrap();
        assert!(a.delete(anna, admin).is_ok());
        assert!(a.delete(anna, anna).is_err());
        assert!(a.get(admin).is_none());
        assert_eq!(a.list().len(), 3);
        let b = Auth::load(&dir);
        assert_eq!(b.list().len(), 3, "gespeichert");
        assert!(b.create("Neu", "neu-neu", Role::Member).unwrap() > ben2, "Nummern werden nicht wiederverwendet");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn samba_names() {
        assert_eq!(smb_name("Michael"), "michael");
        assert_eq!(smb_name("Jürgen Groß"), "juergen-gross");
        assert_eq!(smb_name("  !!  "), "u");
        assert_eq!(smb_name("1. Kind"), "u1.-kind");
        assert_eq!(smb_name("root"), "root-uf");
        assert_eq!(smb_name("Ünal"), "uenal");
        assert!(smb_name(&"x".repeat(80)).len() <= 30);
    }
}
