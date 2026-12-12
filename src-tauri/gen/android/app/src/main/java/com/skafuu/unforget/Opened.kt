package com.skafuu.unforget

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import java.io.File

// „Öffnen mit → Unforget“ (Fotos, Videos, PDF aus WhatsApp, Dateien, Downloads …): Inhalt in den Cache der App kopieren
// (die Leseerlaubnis gilt nur kurz) und fuer die Oberflaeche vormerken (MediaPlugin.takeOpened). Nur ansehen – die Datei
// kommt nicht in die Bibliothek. Im Cache bleiben hoechstens die letzten 5.
object Opened {
  private val pending = mutableListOf<String>()

  fun take(ctx: Context, intent: Intent?) {
    if (intent?.action != Intent.ACTION_VIEW) return
    val uri = intent.data ?: return
    // nur einmal (auch nach Drehen des Bildschirms)
    intent.action = null
    val app = ctx.applicationContext
    Thread {
      try {
        val f = copy(app, uri, intent.type)
        synchronized(pending) { pending.add(f.absolutePath) }
      } catch (_: Throwable) {
      }
    }.start()
  }

  fun drain(): List<String> = synchronized(pending) { val l = pending.toList(); pending.clear(); l }

  private fun copy(ctx: Context, uri: Uri, type: String?): File {
    val dir = File(ctx.cacheDir, "geoeffnet").apply { mkdirs() }
    dir.listFiles()?.sortedByDescending { it.lastModified() }?.drop(4)?.forEach { it.delete() }
    var name = if (uri.scheme == "file") File(uri.path ?: "").name else null
    if (name.isNullOrBlank()) {
      ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
        if (c.moveToFirst()) name = c.getString(0)
      }
    }
    var n = (name ?: "datei").replace(Regex("[\\\\/:*?\"<>|]"), "_")
    if (!n.contains('.')) {
      val mime = type ?: ctx.contentResolver.getType(uri)
      val ext = android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(mime ?: "") ?: "bin"
      n = "$n.$ext"
    }
    val dst = File(dir, n)
    ctx.contentResolver.openInputStream(uri)!!.use { inp -> dst.outputStream().use { inp.copyTo(it) } }
    return dst
  }
}
