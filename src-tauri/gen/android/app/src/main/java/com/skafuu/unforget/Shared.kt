package com.skafuu.unforget

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import java.io.File

// 0.4 „Teilen → Unforget“ (eine oder mehrere Dateien aus anderen Apps): Inhalt in den Cache der App kopieren (die
// Leseerlaubnis gilt nur kurz) und fuer die Oberflaeche vormerken (MediaPlugin.takeShared). Dort waehlt man den
// Zielordner am PC/Server; uebertragen wird im Hintergrund, danach entfernt Unforget die Kopien (filenet.rs, temp).
object Shared {
  private val pending = mutableListOf<String>()
  @Volatile private var copying = 0

  fun take(ctx: Context, intent: Intent?) {
    val act = intent?.action ?: return
    if (act != Intent.ACTION_SEND && act != Intent.ACTION_SEND_MULTIPLE) return
    val uris = mutableListOf<Uri>()
    if (act == Intent.ACTION_SEND) {
      stream(intent)?.let { uris.add(it) }
    } else {
      streams(intent)?.let { uris.addAll(it) }
    }
    // nur einmal (auch nach Drehen des Bildschirms)
    intent.action = null
    if (uris.isEmpty()) return
    val app = ctx.applicationContext
    synchronized(this) { copying++ }
    Thread {
      val batch = File(app.cacheDir, "geteilt/" + System.currentTimeMillis()).apply { mkdirs() }
      val got = mutableListOf<String>()
      for (u in uris) {
        try { got.add(copy(app, u, batch).absolutePath) } catch (_: Throwable) {}
      }
      synchronized(pending) { pending.addAll(got) }
      synchronized(this) { copying-- }
    }.start()
  }

  @Suppress("DEPRECATION")
  private fun stream(i: Intent): Uri? =
    if (Build.VERSION.SDK_INT >= 33) i.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java) else i.getParcelableExtra(Intent.EXTRA_STREAM)

  @Suppress("DEPRECATION")
  private fun streams(i: Intent): List<Uri>? =
    if (Build.VERSION.SDK_INT >= 33) i.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java) else i.getParcelableArrayListExtra(Intent.EXTRA_STREAM)

  /// vorgemerkte Dateien; busy = es wird noch kopiert (die Oberflaeche fragt gleich noch einmal)
  fun drain(): Pair<List<String>, Boolean> = synchronized(pending) { val l = pending.toList(); pending.clear(); Pair(l, copying > 0) }

  private fun copy(ctx: Context, uri: Uri, dir: File): File {
    var name = if (uri.scheme == "file") File(uri.path ?: "").name else null
    if (name.isNullOrBlank()) {
      ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
        if (c.moveToFirst()) name = c.getString(0)
      }
    }
    var n = (name ?: "datei").replace(Regex("[\\\\/:*?\"<>|]"), "_")
    if (!n.contains('.')) {
      val ext = android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(ctx.contentResolver.getType(uri) ?: "") ?: "bin"
      n = "$n.$ext"
    }
    var dst = File(dir, n)
    var k = 1
    while (dst.exists()) { k++; dst = File(dir, n.substringBeforeLast('.') + " ($k)." + n.substringAfterLast('.')) }
    ctx.contentResolver.openInputStream(uri)!!.use { inp -> dst.outputStream().use { inp.copyTo(it) } }
    return dst
  }

  /// alte Kopien aufraeumen (aelter als ein Tag – falls die Oberflaeche nie danach gefragt hat)
  fun clean(ctx: Context) {
    val root = File(ctx.cacheDir, "geteilt")
    val old = System.currentTimeMillis() - 24 * 3600 * 1000L
    root.listFiles()?.filter { it.lastModified() < old }?.forEach { it.deleteRecursively() }
  }
}
