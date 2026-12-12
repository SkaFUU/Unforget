package com.skafuu.unforget

import android.content.Context
import android.os.Build
import org.json.JSONArray
import org.json.JSONObject

// Bruecke fuer die App ohne Fenster (Sichern im Hintergrund): dieselben Aufrufe wie MediaPlugin.kt, soweit sie ohne
// Activity gehen. Rust ruft call(Name, JSON) ueber JNI auf; Antwort JSON, Fehler als Ausnahme.
object Bridge {
  @Volatile var ctx: Context? = null

  @JvmStatic
  fun call(cmd: String, args: String): String {
    val c = ctx ?: throw IllegalStateException("kein Context")
    val a = if (args.isBlank() || args == "null") JSONObject() else JSONObject(args)
    val r: Any = when (cmd) {
      "allFiles" -> JSONObject().put("granted", Device.allFiles())
      "freeSpace" -> JSONObject().put("free", Device.freeSpace())
      "scanFile" -> { Device.scanFile(c, list(a.optJSONArray("paths"))); JSONObject() }
      "mediaDirs" -> JSONObject().put("dirs", Device.mediaDirs(c))
      // neue/geloeschte Fotos seit dem letzten Stand (MediaWatch.kt) – laeuft im Faden von Rust, nicht im Hauptfaden
      "mediaChanges" -> MediaWatch.changes(c, a)
      "power" -> JSONObject().put("charging", Device.charging(c))
      "net" -> Device.net(c)
      "decode" -> { Device.decode(a.getString("src"), a.getString("dst"), a.optInt("size", 1024)); JSONObject() }
      "deviceInfo" -> JSONObject().put("release", Build.VERSION.RELEASE).put("sdk", Build.VERSION.SDK_INT).put("maker", Build.MANUFACTURER ?: "").put("model", Build.MODEL ?: "")
      // ohne Fenster gibt es keinen Bildschirm zum Anlassen
      "keepScreenOn" -> JSONObject()
      "takeOpened" -> JSONObject().put("paths", JSONArray())
      "takeShared" -> JSONObject().put("paths", JSONArray()).put("busy", false)
      // Netzlaufwerke (Uebertragung laeuft evtl. ohne Fenster weiter)
      "secretGet" -> JSONObject().put("value", Secrets.get(c, a.optString("id")))
      "bgStart" -> JSONObject().put("started", Backup.start(c))
      "bgSchedule" -> { Backup.schedule(c, a.optBoolean("on"), a.optBoolean("wifi", true), a.optBoolean("charging")); JSONObject() }
      "bgState" -> Backup.state(c)
      else -> throw IllegalStateException("ohne Fenster nicht moeglich: $cmd")
    }
    return r.toString()
  }

  private fun list(a: JSONArray?): List<String> = if (a == null) emptyList() else (0 until a.length()).map { a.getString(it) }
}
