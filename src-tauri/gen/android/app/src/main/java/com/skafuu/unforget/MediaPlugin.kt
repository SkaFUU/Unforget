package com.skafuu.unforget

import android.app.Activity
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.content.Intent
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import app.tauri.plugin.JSObject
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin
import java.io.File
import java.io.FileOutputStream

@InvokeArg
class DecodeArgs {
  lateinit var src: String
  lateinit var dst: String
  var size: Int = 1024
}

@InvokeArg
class UriArgs {
  var uri: String = ""
}

@InvokeArg
class PathsArgs {
  var paths: List<String> = emptyList()
}

@InvokeArg
class OnArgs {
  var on: Boolean = false
}

@InvokeArg
class ShareArgs {
  var paths: Array<String> = arrayOf()
  var title: String = ""
}

@InvokeArg
class SecretArgs {
  var id: String = ""
  var value: String = ""
}

@InvokeArg
class OpenArgs {
  var path: String = ""
  var title: String = ""
}

@InvokeArg
class TextArgs {
  var text: String = ""
  var title: String = ""
}

@InvokeArg
class ScheduleArgs {
  var on: Boolean = false
  var wifi: Boolean = true
  var charging: Boolean = false
}

@InvokeArg
class WhatArgs {
  var what: String = ""
}

@InvokeArg
class FullArgs {
  var on: Boolean = false
  var landscape: Boolean = false
}

// Plugin mit Fenster. Was ohne Activity geht, steht in Device.kt (dieselben Funktionen nutzt Bridge.kt fuer das
// Sichern im Hintergrund ohne Fenster).
@TauriPlugin
class MediaPlugin(private val activity: Activity) : Plugin(activity) {
  init {
    Bridge.ctx = activity.applicationContext
  }

  // Dekodierer von Android fuer den Kern (Standbild aus Videos, HEIC/AVIF …), siehe Device.decode
  @Command
  fun decode(invoke: Invoke) {
    val a = invoke.parseArgs(DecodeArgs::class.java)
    try {
      Device.decode(a.src, a.dst, a.size)
      invoke.resolve()
    } catch (e: Throwable) {
      invoke.reject(e.message ?: e.toString())
    }
  }

  // 0.4.4 Vollbild fuer Videos (wie Google Fotos): Status- und Navigationsleiste aus (kommen beim Wischen vom Rand kurz
  // wieder), Querformat-Video dreht ins Querformat. Die WebView kann Element-Vollbild nicht (kein onShowCustomView).
  // Aus: Leisten wieder an, Drehung wieder frei.
  @Command
  fun fullscreen(invoke: Invoke) {
    val a = invoke.parseArgs(FullArgs::class.java)
    activity.runOnUiThread {
      val c = androidx.core.view.WindowCompat.getInsetsController(activity.window, activity.window.decorView)
      if (a.on) {
        c.systemBarsBehavior = androidx.core.view.WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        c.hide(androidx.core.view.WindowInsetsCompat.Type.systemBars())
      } else {
        c.show(androidx.core.view.WindowInsetsCompat.Type.systemBars())
      }
      activity.requestedOrientation = if (a.on && a.landscape) android.content.pm.ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        else android.content.pm.ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }
    invoke.resolve()
  }

  // 1.2 P13 Fotos drucken: Android-Druckdienst, alle Fotos als ein Auftrag (PhotoPrint.kt)
  @Command
  fun printPhotos(invoke: Invoke) {
    val a = invoke.parseArgs(ShareArgs::class.java)
    activity.runOnUiThread {
      try {
        val pm = activity.getSystemService(android.content.Context.PRINT_SERVICE) as android.print.PrintManager
        val name = a.title.ifBlank { "Unforget" }
        pm.print(name, PhotoPrint(activity, a.paths.toList(), "$name.pdf"), null)
        invoke.resolve()
      } catch (e: Throwable) {
        invoke.reject(e.message ?: e.toString())
      }
    }
  }

  // „Zugriff auf alle Dateien“ (Android 11+): noetig fuer PDFs/Office und zum Aendern fremder Fotos
  @Command
  fun allFiles(invoke: Invoke) {
    invoke.resolve(JSObject().put("granted", Device.allFiles()))
  }

  // M16: Fotos lesen erlaubt? fresh = gerade in der Abfrage erteilt (einmal gemeldet)
  @Command
  fun mediaAccess(invoke: Invoke) {
    val fresh = MainActivity.mediaFresh
    MainActivity.mediaFresh = false
    invoke.resolve(JSObject().put("granted", MainActivity.mediaGranted(activity)).put("fresh", fresh))
  }

  // M16: Knopf „Zugriff erlauben“: Abfrage zeigen bzw. App-Einstellungen, wenn Android nicht mehr fragt
  @Command
  fun mediaRequest(invoke: Invoke) {
    activity.runOnUiThread {
      try { MainActivity.askMedia(activity, true) } catch (e: Throwable) {}
    }
    invoke.resolve()
  }

  // ---------- Sichern im Hintergrund (Backup.kt) ----------
  // Netz: verbunden, ohne Volumenbegrenzung (WLAN) – fuer „Nur im WLAN“
  @Command
  fun net(invoke: Invoke) {
    val n = Device.net(activity)
    invoke.resolve(JSObject().put("connected", n.getBoolean("connected")).put("unmetered", n.getBoolean("unmetered")))
  }

  // Uebertragung beginnt: Dienst mit Benachrichtigung. Beim ersten Mal (Android 13+) erst die Erlaubnis fuer
  // Benachrichtigungen erfragen – ohne sie laeuft nichts im Hintergrund (MainActivity startet den Dienst nach dem Ja).
  @Command
  fun bgStart(invoke: Invoke) {
    val st = Backup.state(activity)
    if (st.getString("notify") == "ask") {
      Backup.markAsked(activity)
      MainActivity.startAfterGrant = true
      androidx.core.app.ActivityCompat.requestPermissions(activity, arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), MainActivity.REQ_NOTIFY)
      invoke.resolve(JSObject().put("started", "asking"))
      return
    }
    invoke.resolve(JSObject().put("started", Backup.start(activity)))
  }

  @Command
  fun bgSchedule(invoke: Invoke) {
    val a = invoke.parseArgs(ScheduleArgs::class.java)
    Backup.schedule(activity, a.on, a.wifi, a.charging)
    invoke.resolve()
  }

  @Command
  fun bgState(invoke: Invoke) {
    val s = Backup.state(activity)
    invoke.resolve(JSObject().put("android", true).put("notify", s.getString("notify")).put("battery", s.getBoolean("battery"))
      .put("sdk", s.getInt("sdk")).put("service", s.getBoolean("service")))
  }

  // nur auf Knopfdruck: notify = Erlaubnis erfragen bzw. Einstellung der Benachrichtigungen oeffnen,
  // battery = Liste „Akku-Optimierung“ oeffnen (dort Unforget auf „Nicht optimieren“ stellen)
  @Command
  fun bgAction(invoke: Invoke) {
    val what = invoke.parseArgs(WhatArgs::class.java).what
    try {
      when (what) {
        "notify" -> {
          if (Build.VERSION.SDK_INT >= 33 && Backup.state(activity).getString("notify") == "ask") {
            Backup.markAsked(activity)
            MainActivity.startAfterGrant = true
            androidx.core.app.ActivityCompat.requestPermissions(activity, arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), MainActivity.REQ_NOTIFY)
          } else if (Build.VERSION.SDK_INT >= 26) {
            activity.startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName))
          } else {
            activity.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + activity.packageName)))
          }
        }
        "battery" -> activity.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
        else -> throw IllegalArgumentException(what)
      }
      invoke.resolve()
    } catch (e: Throwable) {
      try { activity.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + activity.packageName))) } catch (x: Throwable) {}
      invoke.resolve()
    }
  }

  // Tippen auf die Benachrichtigung: welche Ansicht zeigen („backup“), einmal
  @Command
  fun takeView(invoke: Invoke) {
    val v = MainActivity.pendingView
    MainActivity.pendingView = null
    invoke.resolve(JSObject().put("view", v ?: ""))
  }

  // Zurück-Taste ganz oben (Fotos, nichts offen): App in den Hintergrund wie bei Android üblich (nicht beenden)
  @Command
  fun leave(invoke: Invoke) {
    activity.runOnUiThread { activity.moveTaskToBack(true) }
    invoke.resolve()
  }

  // Einstellungsseite dieser App fuer „Zugriff auf alle Dateien“ oeffnen
  @Command
  fun allFilesRequest(invoke: Invoke) {
    if (Build.VERSION.SDK_INT >= 30) {
      try {
        activity.startActivity(Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:" + activity.packageName)))
      } catch (e: Throwable) {
        activity.startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
      }
    }
    invoke.resolve()
  }

  // Fotos an andere Apps (WhatsApp, Mail …): Teilen-Menue von Android ueber den FileProvider (nur Leserecht)
  @Command
  fun shareFiles(invoke: Invoke) {
    val a = invoke.parseArgs(ShareArgs::class.java)
    try {
      val auth = activity.packageName + ".fileprovider"
      val uris = ArrayList(a.paths.map { androidx.core.content.FileProvider.getUriForFile(activity, auth, File(it)) })
      if (uris.isEmpty()) throw IllegalStateException("Keine Datei zum Teilen")
      val mimes = a.paths.map { p ->
        android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(p.substringAfterLast('.', "").lowercase()) ?: "application/octet-stream"
      }.distinct()
      val type = when {
        mimes.size == 1 -> mimes[0]
        mimes.all { it.startsWith("image/") } -> "image/*"
        mimes.all { it.startsWith("image/") || it.startsWith("video/") } -> "*/*"
        else -> "*/*"
      }
      val send = if (uris.size == 1) Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, uris[0])
        else Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris)
      send.type = type
      send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      // Leserecht auch ueber die Auswahl hinweg weitergeben
      val clip = android.content.ClipData.newRawUri("", uris[0])
      for (u in uris.drop(1)) clip.addItem(android.content.ClipData.Item(u))
      send.clipData = clip
      val chooser = Intent.createChooser(send, a.title.ifEmpty { null })
      chooser.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      activity.startActivity(chooser)
      invoke.resolve()
    } catch (e: Throwable) {
      invoke.reject(e.message ?: e.toString())
    }
  }

  // 0.4.2 „Text“ im Betrachter: erkannten Text an andere Apps geben (Teilen-Menue, nur Text)
  @Command
  fun shareText(invoke: Invoke) {
    val a = invoke.parseArgs(TextArgs::class.java)
    try {
      if (a.text.isEmpty()) throw IllegalStateException("Kein Text")
      val send = Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_TEXT, a.text)
      send.type = "text/plain"
      activity.startActivity(Intent.createChooser(send, a.title.ifEmpty { null }))
      invoke.resolve()
    } catch (e: Throwable) {
      invoke.reject(e.message ?: e.toString())
    }
  }

  // 0.4 „Öffnen mit …“: Datei in einer anderen App ansehen (PDF-Leser, Office …) – ACTION_VIEW ueber den FileProvider,
  // nur Leserecht. Immer mit Auswahl, damit nicht still eine Standard-App greift.
  @Command
  fun openFile(invoke: Invoke) {
    val a = invoke.parseArgs(OpenArgs::class.java)
    try {
      val f = File(a.path)
      if (!f.isFile) throw IllegalStateException("Datei nicht gefunden")
      val uri = androidx.core.content.FileProvider.getUriForFile(activity, activity.packageName + ".fileprovider", f)
      val mime = android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(f.extension.lowercase()) ?: "application/octet-stream"
      val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      val chooser = Intent.createChooser(view, a.title.ifEmpty { null }).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      activity.startActivity(chooser)
      invoke.resolve()
    } catch (e: android.content.ActivityNotFoundException) {
      invoke.reject("Keine App zum Öffnen dieser Datei")
    } catch (e: Throwable) {
      invoke.reject(e.message ?: e.toString())
    }
  }

  // 0.4 Netzlaufwerke: Passwort im Android-Keystore (Secrets.kt) speichern, lesen, loeschen
  @Command
  fun secretPut(invoke: Invoke) {
    val a = invoke.parseArgs(SecretArgs::class.java)
    try { Secrets.put(activity, a.id, a.value); invoke.resolve() } catch (e: Throwable) { invoke.reject(e.message ?: e.toString()) }
  }

  @Command
  fun secretGet(invoke: Invoke) {
    val a = invoke.parseArgs(SecretArgs::class.java)
    try { invoke.resolve(JSObject().put("value", Secrets.get(activity, a.id))) } catch (e: Throwable) { invoke.reject(e.message ?: e.toString()) }
  }

  @Command
  fun secretDel(invoke: Invoke) {
    val a = invoke.parseArgs(SecretArgs::class.java)
    Secrets.remove(activity, a.id)
    invoke.resolve()
  }

  // „Öffnen mit“: seit dem letzten Aufruf geoeffnete fremde Dateien (Pfade im Cache, siehe Opened.kt)
  @Command
  fun takeOpened(invoke: Invoke) {
    val arr = app.tauri.plugin.JSArray()
    for (p in Opened.drain()) arr.put(p)
    invoke.resolve(JSObject().put("paths", arr))
  }

  // 0.4 „Teilen → Unforget“: vorgemerkte Kopien (Shared.kt); busy = es wird noch kopiert
  @Command
  fun takeShared(invoke: Invoke) {
    val arr = app.tauri.plugin.JSArray()
    val (paths, busy) = Shared.drain()
    for (p in paths) arr.put(p)
    invoke.resolve(JSObject().put("paths", arr).put("busy", busy))
  }

  // Standard-Apps des Systems oeffnen (Hinweis „Fotos immer mit Unforget öffnen?“)
  @Command
  fun openDefaultApps(invoke: Invoke) {
    try {
      activity.startActivity(Intent(Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS))
    } catch (e: Throwable) {
      activity.startActivity(Intent(Settings.ACTION_SETTINGS))
    }
    invoke.resolve()
  }

  // mailto:… in der Mail-App oeffnen („Problem melden“: vorausgefuellt, gesendet wird nur vom Nutzer)
  @Command
  fun openUri(invoke: Invoke) {
    val a = invoke.parseArgs(UriArgs::class.java)
    try {
      activity.startActivity(Intent(Intent.ACTION_SENDTO, Uri.parse(a.uri)))
      invoke.resolve()
    } catch (e: Throwable) {
      invoke.reject("keine-mail-app")
    }
  }

  // „Problem melden“: Android-Version und Modell (kein vom Nutzer vergebener Geraetename)
  @Command
  fun deviceInfo(invoke: Invoke) {
    invoke.resolve(JSObject().put("release", Build.VERSION.RELEASE).put("sdk", Build.VERSION.SDK_INT)
      .put("maker", Build.MANUFACTURER ?: "").put("model", Build.MODEL ?: ""))
  }

  // Laedt das Handy? (Fotos zum PC schicken standardmaessig nur beim Laden)
  // Bildschirm an lassen, solange Fotos zum PC gehen (wirkt nur, solange Unforget im Vordergrund ist; keine
  // Berechtigung noetig). Danach wieder normal.
  @Command
  fun keepScreenOn(invoke: Invoke) {
    val on = invoke.parseArgs(OnArgs::class.java).on
    activity.runOnUiThread {
      val f = android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
      if (on) activity.window.addFlags(f) else activity.window.clearFlags(f)
    }
    invoke.resolve()
  }

  // Freier Speicher am Handy (Auftraege PC -> Handy pruefen vorher, ob er reicht)
  @Command
  fun freeSpace(invoke: Invoke) {
    invoke.resolve(JSObject().put("free", Device.freeSpace()))
  }

  // Fertig kopierte Dateien dem MediaScanner melden (Galerie/Dateien sehen sie sofort); keine Berechtigung noetig
  @Command
  fun scanFile(invoke: Invoke) {
    Device.scanFile(activity, invoke.parseArgs(PathsArgs::class.java).paths)
    invoke.resolve()
  }

  // Ordner mit Fotos/Videos am Handy (MediaStore, ohne „Alle Dateien“): relativer Pfad + Anzahl.
  // Fuer die Frage „Neuer Ordner – anzeigen? sichern?“ (nur Ordner, keine Dateinamen)
  @Command
  fun mediaDirs(invoke: Invoke) {
    try {
      val src = Device.mediaDirs(activity)
      val arr = app.tauri.plugin.JSArray()
      for (i in 0 until src.length()) {
        val o = src.getJSONObject(i)
        arr.put(JSObject().put("dir", o.getString("dir")).put("n", o.getInt("n")).put("b", o.getLong("b")))
      }
      invoke.resolve(JSObject().put("dirs", arr))
    } catch (e: Throwable) {
      invoke.reject(e.message ?: e.toString())
    }
  }

  @Command
  fun power(invoke: Invoke) {
    invoke.resolve(JSObject().put("charging", Device.charging(activity)))
  }
}
