package com.skafuu.unforget

import android.content.Context

// Verbindung zur App in Rust (src-tauri/src/android_bg.rs) fuer das Sichern im Hintergrund (Backup.kt).
// start: App ohne Fenster starten (laeuft sie schon – mit oder ohne Fenster –, passiert nichts).
object Native {
  @Volatile private var loaded = false

  // nur die Bibliothek (die App mit Fenster laedt sie ohnehin; doppelt laden ist harmlos)
  fun load() {
    synchronized(this) {
      if (!loaded) {
        System.loadLibrary("unforget_lib")
        loaded = true
      }
    }
  }

  fun ensure(ctx: Context) {
    val app = ctx.applicationContext
    Bridge.ctx = app
    load()
    val version = try { app.packageManager.getPackageInfo(app.packageName, 0).versionName ?: "" } catch (e: Throwable) { "" }
    start(app.dataDir.absolutePath, app.cacheDir.absolutePath, version)
  }

  @JvmStatic external fun start(data: String, cache: String, version: String)
  @JvmStatic external fun status(): String
  @JvmStatic external fun kick()
  @JvmStatic external fun pause()
  @JvmStatic external fun timeout(until: Long)
  // Mediathek geaendert (MediaWatch.kt): Rust fragt die neuen Eintraege ab
  @JvmStatic external fun mediaChanged()
}
