// Android: Sichern im Hintergrund (0.3.0) – Kotlin (Backup.kt/Native.kt) ruft die App ueber JNI auf.
// start: die App ohne Fenster starten (WorkManager nach Neustart, WLAN zurueck …); laeuft sie schon (mit Fenster oder
// ohne), passiert nichts. Dieselbe App uebernimmt spaeter das Fenster (host.rs set_host).
// Ohne Fenster gibt es kein Tauri-Plugin: Rust ruft Bridge.call(Name, JSON) in Kotlin auf (dieselben Funktionen wie
// MediaPlugin, soweit sie ohne Activity gehen).
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::{jlong, jstring};
use jni::{JNIEnv, JavaVM};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

static VM: OnceLock<JavaVM> = OnceLock::new();
static BRIDGE: OnceLock<GlobalRef> = OnceLock::new();

/// Huelle ohne Fenster: Ereignisse gehen ins Leere (keine Oberflaeche), Pfade wie bei Tauri auf Android
/// (Daten = context.dataDir, Cache = context.cacheDir; siehe tauri path/android.rs)
struct BgHost {
    data: PathBuf,
    cache: PathBuf,
    version: String,
}

impl uf_app::Host for BgHost {
    fn emit(&self, _event: &str, _payload: Value) {}
    fn app_data_dir(&self) -> std::io::Result<PathBuf> {
        Ok(self.data.clone())
    }
    fn app_local_data_dir(&self) -> std::io::Result<PathBuf> {
        Ok(self.data.clone())
    }
    fn app_cache_dir(&self) -> std::io::Result<PathBuf> {
        Ok(self.cache.clone())
    }
    fn resource_dir(&self) -> std::io::Result<PathBuf> {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "ohne Fenster keine Ressourcen"))
    }
    fn version(&self) -> String {
        self.version.clone()
    }
}

/// Bridge.call(cmd, json) in Kotlin aufrufen (aus jedem Faden)
fn bridge_call(cmd: &str, args: Value) -> Result<Value, String> {
    let vm = VM.get().ok_or("JNI nicht bereit")?;
    let cls = BRIDGE.get().ok_or("Bridge fehlt")?;
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let jcmd = env.new_string(cmd).map_err(|e| e.to_string())?;
    let jargs = env.new_string(args.to_string()).map_err(|e| e.to_string())?;
    let class: &JClass = cls.as_obj().into();
    let r = env.call_static_method(class, "call", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", &[JValue::Object(&jcmd), JValue::Object(&jargs)]);
    match r {
        Ok(v) => {
            let o = v.l().map_err(|e| e.to_string())?;
            let s: String = env.get_string(&JString::from(o)).map_err(|e| e.to_string())?.into();
            serde_json::from_str(&s).map_err(|e| e.to_string())
        }
        Err(e) => {
            // Ausnahme in Kotlin: Text holen, aufraeumen
            let msg = if env.exception_check().unwrap_or(false) {
                let ex = env.exception_occurred().ok();
                let _ = env.exception_clear();
                ex.and_then(|ex| env.call_method(&ex, "toString", "()Ljava/lang/String;", &[]).ok())
                    .and_then(|v| v.l().ok())
                    .and_then(|o| env.get_string(&JString::from(o)).ok().map(String::from))
                    .unwrap_or_else(|| e.to_string())
            } else {
                e.to_string()
            };
            Err(msg)
        }
    }
}

fn s(env: &mut JNIEnv, j: &JString) -> String {
    env.get_string(j).map(String::from).unwrap_or_default()
}

/// JavaVM und Klasse Bridge merken (aus einem Java-Faden mit dem Klassenlader der App; aus Rust-Faeden ginge das nicht)
fn bind(env: &mut JNIEnv) {
    if VM.get().is_none() {
        if let Ok(vm) = env.get_java_vm() {
            let _ = VM.set(vm);
        }
    }
    if BRIDGE.get().is_none() {
        if let Ok(c) = env.find_class("com/skafuu/unforget/Bridge") {
            if let Ok(g) = env.new_global_ref(JObject::from(c)) {
                let _ = BRIDGE.set(g);
            }
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_skafuu_unforget_Native_start(mut env: JNIEnv, _c: JClass, data: JString, cache: JString, version: JString) {
    bind(&mut env);
    if uf_app::AppHandle::global().is_some_and(|a| a.ready()) {
        return;
    }
    let host = BgHost { data: PathBuf::from(s(&mut env, &data)), cache: PathBuf::from(s(&mut env, &cache)), version: s(&mut env, &version) };
    // ohne Fenster: Geraete-Funktionen ueber die Bruecke (das Plugin ersetzt sie, sobald das Fenster kommt)
    if uf_app::MEDIA.get().is_none() {
        let _ = uf_app::MEDIA.set(uf_app::host::Media(Box::new(bridge_call)));
    }
    uf_core::platform::set_system_decoder(Box::new(|src, dst, size| {
        bridge_call("decode", serde_json::json!({ "src": src.to_string_lossy(), "dst": dst.to_string_lossy(), "size": size })).map(|_| ())
    }));
    let host = Arc::new(host);
    let started = uf_app::AppHandle::global_or_new(host.clone()).start(host, |a| {
        // ohne Fenster: im Hintergrund (keine offene Anfrage beim PC, kein Durchsehen der Ordner bei jedem Foto). Kommt
        // das Fenster, meldet die Oberflaeche es (sync_visible)
        uf_app::transfer::FOREGROUND.store(false, std::sync::atomic::Ordering::Relaxed);
        uf_app::init(a)
    });
    match started {
        Ok(false) => {} // ein anderer Auftrag oder das Fenster war schneller
        Ok(true) => uf_core::uflog!("hintergrund", "Unforget ohne Fenster gestartet (Sichern im Hintergrund)"),
        Err(e) => uf_core::uflog!("fehler", "Start ohne Fenster: {e}"),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_skafuu_unforget_Native_status(env: JNIEnv, _c: JClass) -> jstring {
    let v = uf_app::bg::status().to_string();
    env.new_string(v).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Mit der laufenden App etwas tun – erst, wenn sie fertig gestartet ist. Der Auftrag von WorkManager kann genau
/// kommen, während die App mit Fenster noch hochfährt (nach einem Update gesehen, 0.4): dann kurz warten (in einem
/// eigenen Faden, Kotlin wartet nicht), statt den Zustand zu früh abzufragen und abzubrechen.
fn when_ready(f: impl FnOnce(&uf_app::AppHandle) + Send + 'static) {
    if let Some(a) = uf_app::AppHandle::global().filter(|a| a.ready()) {
        return f(&a);
    }
    std::thread::spawn(move || {
        for _ in 0..60 {
            if let Some(a) = uf_app::AppHandle::global().filter(|a| a.ready()) {
                return f(&a);
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_com_skafuu_unforget_Native_kick(_env: JNIEnv, _c: JClass) {
    when_ready(|a| uf_app::bg::kick(a));
}

#[no_mangle]
pub extern "system" fn Java_com_skafuu_unforget_Native_pause(_env: JNIEnv, _c: JClass) {
    when_ready(|a| uf_app::bg::pause(a));
}

/// Mediathek geaendert bzw. Unforget im Vordergrund (MediaWatch.kt): neue Fotos sofort eintragen (quick.rs).
/// Abgefragt wird direkt ueber Bridge.call im Faden von Rust (nicht ueber das Plugin, das im Hauptfaden liefe).
#[no_mangle]
pub extern "system" fn Java_com_skafuu_unforget_Native_mediaChanged(mut env: JNIEnv, _c: JClass) {
    bind(&mut env);
    uf_app::quick::set_media_source(Box::new(|args| bridge_call("mediaChanges", args)));
    when_ready(|a| uf_app::quick::media_kick(a));
}

#[no_mangle]
pub extern "system" fn Java_com_skafuu_unforget_Native_timeout(_env: JNIEnv, _c: JClass, until: jlong) {
    when_ready(move |a| uf_app::bg::timeout(a, until));
}
