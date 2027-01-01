package com.skafuu.unforget

import android.content.ContentResolver
import android.content.Context
import android.database.ContentObserver
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.MediaStore
import org.json.JSONArray
import org.json.JSONObject

// Neue Fotos sofort in Unforget (wie bei Google Fotos): Android meldet Aenderungen der Mediathek.
// - start (Unforget im Vordergrund): Beobachter auf Bilder und Videos, gebuendelt hoechstens alle 300 ms; dazu einmal
//   sofort (Start/Zurueckkommen). stop: beim Verlassen wieder ab – im Hintergrund
//   weckt Android den PhotoWatchWorker (Backup.kt).
// - Jede Meldung ruft Native.mediaChanged; Rust (quick.rs) fragt dann ueber Bridge.call("mediaChanges") ab, was neu ist:
//   ab Android 11 ueber die Generation der Mediathek (GENERATION_MODIFIED > letzter Stand), sonst DATE_ADDED.
//   Den Stand merkt sich Rust in den Einstellungen („mediaSince“).
// - Geloeschte: Nummer -> Pfad im Speicher; faellt die Zahl der Eintraege, wird verglichen.
// Keine Berechtigung ausser dem Lesen der Fotos (wie bisher), keine Benachrichtigung.
object MediaWatch {
  private val main = Handler(Looper.getMainLooper())
  private var observer: ContentObserver? = null
  // Unforget im Vordergrund: der Beobachter meldet neue Fotos selbst (Backup.kt muss nicht wecken)
  val foreground get() = observer != null
  private var lastFire = 0L
  private var scheduled = false
  private val lock = Any()
  // Mediathek-Nummer -> Pfad; null = noch nicht aufgebaut (erste Abfrage meldet nichts als geloescht)
  private var known: HashMap<Long, String>? = null

  fun start(ctx: Context) {
    if (observer == null) {
      val o = object : ContentObserver(main) {
        override fun onChange(selfChange: Boolean) {
          changed()
        }
      }
      val cr = ctx.applicationContext.contentResolver
      try {
        cr.registerContentObserver(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, true, o)
        cr.registerContentObserver(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, true, o)
        observer = o
      } catch (e: Throwable) {}
    }
    fire()
  }

  fun stop(ctx: Context) {
    observer?.let { try { ctx.applicationContext.contentResolver.unregisterContentObserver(it) } catch (e: Throwable) {} }
    observer = null
  }

  // sofort, danach hoechstens alle 300 ms (die Kamera meldet ein Foto oft mehrmals)
  private fun changed() {
    if (scheduled) return
    val wait = lastFire + 300 - SystemClock.uptimeMillis()
    if (wait <= 0) fire() else {
      scheduled = true
      main.postDelayed({ scheduled = false; fire() }, wait)
    }
  }

  private fun fire() {
    lastFire = SystemClock.uptimeMillis()
    try {
      Native.load()
      Native.mediaChanged()
    } catch (e: Throwable) {
      android.util.Log.w("Unforget", "mediaChanged: $e")
    }
  }

  private const val TYPES = "(" + MediaStore.Files.FileColumns.MEDIA_TYPE + "=" + MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE +
    " OR " + MediaStore.Files.FileColumns.MEDIA_TYPE + "=" + MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO + ")"

  private fun each(cr: ContentResolver, uri: Uri, where: String, args: Array<String>?, f: (Long, String) -> Unit) {
    @Suppress("DEPRECATION")
    val proj = arrayOf(MediaStore.Files.FileColumns._ID, MediaStore.Files.FileColumns.DATA)
    cr.query(uri, proj, where, args, null)?.use { c ->
      val i = c.getColumnIndexOrThrow(MediaStore.Files.FileColumns._ID)
      val d = c.getColumnIndexOrThrow(MediaStore.Files.FileColumns.DATA)
      while (c.moveToNext()) {
        val p = c.getString(d) ?: continue
        f(c.getLong(i), p)
      }
    }
  }

  private fun count(cr: ContentResolver, uri: Uri): Int =
    cr.query(uri, arrayOf(MediaStore.Files.FileColumns._ID), TYPES, null, null)?.use { it.count } ?: -1

  // Was ist seit „since“ neu/geaendert (add) bzw. weg (del)? Antwort mit dem neuen Stand.
  fun changes(ctx: Context, a: JSONObject): JSONObject {
    val since = a.optJSONObject("since")
    val cr = ctx.contentResolver
    val add = JSONArray()
    val del = JSONArray()
    val out = JSONObject()
    val found = ArrayList<Pair<Long, String>>()
    val uri: Uri
    if (Build.VERSION.SDK_INT >= 30) {
      uri = MediaStore.Files.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
      val ver = MediaStore.getVersion(ctx, MediaStore.VOLUME_EXTERNAL_PRIMARY)
      val gen = MediaStore.getGeneration(ctx, MediaStore.VOLUME_EXTERNAL_PRIMARY)
      out.put("since", JSONObject().put("ver", ver).put("gen", gen))
      // anderer Stand der Mediathek (neu aufgebaut): Nummern passen nicht mehr – der ganze Lauf holt alles nach
      if (since != null && since.optString("ver") == ver && gen > since.optLong("gen")) {
        each(cr, uri, TYPES + " AND " + MediaStore.MediaColumns.GENERATION_MODIFIED + " > ?", arrayOf(since.optLong("gen").toString())) { id, p -> found.add(id to p) }
      }
    } else {
      uri = MediaStore.Files.getContentUri("external")
      var max = since?.optLong("gen") ?: 0L
      if (since != null && since.optString("ver") == "added") {
        cr.query(uri, arrayOf(MediaStore.Files.FileColumns._ID, MediaStore.Files.FileColumns.DATA, MediaStore.MediaColumns.DATE_ADDED),
          TYPES + " AND " + MediaStore.MediaColumns.DATE_ADDED + " >= ?", arrayOf(since.optLong("gen").toString()), null)?.use { c ->
          while (c.moveToNext()) {
            val p = c.getString(1) ?: continue
            found.add(c.getLong(0) to p)
            max = maxOf(max, c.getLong(2))
          }
        }
      } else {
        cr.query(uri, arrayOf("MAX(" + MediaStore.MediaColumns.DATE_ADDED + ")"), TYPES, null, null)?.use { c -> if (c.moveToFirst()) max = c.getLong(0) }
      }
      out.put("since", JSONObject().put("ver", "added").put("gen", max))
    }
    synchronized(lock) {
      val k = known
      for ((id, p) in found) {
        add.put(p)
        // umbenannt/verschoben: alter Pfad ist weg
        val was = k?.put(id, p)
        if (was != null && was != p) del.put(was)
      }
      if (k == null) {
        val m = HashMap<Long, String>()
        each(cr, uri, TYPES, null) { id, p -> m[id] = p }
        known = m
      } else if (count(cr, uri) != k.size) {
        // weniger (geloescht, in den Papierkorb) oder unbekannte dazu: vergleichen
        val m = HashMap<Long, String>()
        each(cr, uri, TYPES, null) { id, p -> m[id] = p }
        for ((id, p) in k) if (!m.containsKey(id)) del.put(p)
        known = m
      }
    }
    return out.put("add", add).put("del", del)
  }
}
