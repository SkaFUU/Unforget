package com.skafuu.unforget

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.media.MediaMetadataRetriever
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Environment
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream

// Geraete-Funktionen ohne Fenster (0.3.0): dieselben fuer das Plugin (MediaPlugin.kt, mit Fenster) und fuer die
// Bruecke (Bridge.kt, Sichern im Hintergrund ohne Fenster). Nur Context, keine Activity.
object Device {
  private val videos = setOf("mp4", "mov", "m4v", "3gp", "mkv", "webm")

  // Dekodierer von Android fuer den Kern (uf-core/platform/other.rs): Standbild aus Videos, HEIC/AVIF und andere
  // Bilder, die Unforget nicht selbst lesen kann. Ergebnis als JPEG in dst, laengere Seite hoechstens size.
  fun decode(src: String, dst: String, size: Int) {
    val ext = src.substringAfterLast('.', "").lowercase()
    val bmp = if (ext in videos) frame(src) else picture(src, size)
    val out = fit(bmp, size)
    FileOutputStream(File(dst)).use { out.compress(Bitmap.CompressFormat.JPEG, 88, it) }
  }

  // „Zugriff auf alle Dateien“ (Android 11+)
  fun allFiles(): Boolean = if (Build.VERSION.SDK_INT >= 30) Environment.isExternalStorageManager() else true

  fun freeSpace(): Long = android.os.StatFs(Environment.getExternalStorageDirectory().path).availableBytes

  // Fertig kopierte Dateien dem MediaScanner melden (Galerie/Dateien sehen sie sofort)
  fun scanFile(ctx: Context, paths: List<String>) {
    if (paths.isNotEmpty()) android.media.MediaScannerConnection.scanFile(ctx, paths.toTypedArray(), null, null)
  }

  // Ordner mit Fotos/Videos (MediaStore): relativer Pfad, Anzahl, Bytes – nur Ordner, keine Dateinamen
  fun mediaDirs(ctx: Context): JSONArray {
    val counts = HashMap<String, Int>()
    val bytes = HashMap<String, Long>()
    val uri = android.provider.MediaStore.Files.getContentUri(if (Build.VERSION.SDK_INT >= 29) android.provider.MediaStore.VOLUME_EXTERNAL_PRIMARY else "external")
    val mt = android.provider.MediaStore.Files.FileColumns.MEDIA_TYPE
    val sel = "$mt=${android.provider.MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE} OR $mt=${android.provider.MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO}"
    val col = if (Build.VERSION.SDK_INT >= 29) android.provider.MediaStore.MediaColumns.RELATIVE_PATH else android.provider.MediaStore.MediaColumns.DATA
    val sz = android.provider.MediaStore.MediaColumns.SIZE
    ctx.contentResolver.query(uri, arrayOf(col, sz), sel, null, null)?.use { cur ->
      val i = cur.getColumnIndexOrThrow(col)
      val j = cur.getColumnIndexOrThrow(sz)
      val root = Environment.getExternalStorageDirectory().path.trimEnd('/') + "/"
      while (cur.moveToNext()) {
        var p = cur.getString(i) ?: continue
        if (Build.VERSION.SDK_INT < 29) { if (!p.startsWith(root)) continue; p = p.removePrefix(root).substringBeforeLast('/', "") }
        p = p.trimEnd('/')
        counts[p] = (counts[p] ?: 0) + 1
        bytes[p] = (bytes[p] ?: 0L) + cur.getLong(j)
      }
    }
    val arr = JSONArray()
    for ((k, n) in counts) arr.put(JSONObject().put("dir", k).put("n", n).put("b", bytes[k] ?: 0L))
    return arr
  }

  fun charging(ctx: Context): Boolean {
    val bm = ctx.getSystemService(Context.BATTERY_SERVICE) as android.os.BatteryManager
    return bm.isCharging
  }

  // Netz: verbunden? ohne Volumenbegrenzung (WLAN)? – fuer „Nur im WLAN“
  fun net(ctx: Context): JSONObject {
    val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
    val caps = cm.getNetworkCapabilities(cm.activeNetwork)
    val connected = caps?.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) == true || caps?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true
    val unmetered = caps != null && (caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) || caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
    return JSONObject().put("connected", caps != null && connected).put("unmetered", unmetered)
  }

  // Videos: ein Bild etwa nach einer Sekunde (der Anfang ist oft schwarz), sonst das erste
  private fun frame(path: String): Bitmap {
    val r = MediaMetadataRetriever()
    try {
      r.setDataSource(path)
      return r.getFrameAtTime(1_000_000, MediaMetadataRetriever.OPTION_CLOSEST_SYNC)
        ?: r.frameAtTime ?: throw IllegalStateException("kein Bild im Video")
    } finally {
      r.release()
    }
  }

  // JPEG klein (Raster-Vorschau): libjpeg verkleinert beim Entpacken um 2/4/8 (inSampleSize); Drehung aus EXIF danach
  private fun jpegSmall(path: String, size: Int): Bitmap? {
    val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(path, o)
    val long = maxOf(o.outWidth, o.outHeight)
    if (long <= 0) return null
    var s = 1
    while (long / (s * 2) >= size) s *= 2
    val b = BitmapFactory.decodeFile(path, BitmapFactory.Options().apply { inSampleSize = s }) ?: return null
    val ori = try { android.media.ExifInterface(path).getAttributeInt(android.media.ExifInterface.TAG_ORIENTATION, 1) } catch (e: Throwable) { 1 }
    val m = android.graphics.Matrix()
    when (ori) {
      2 -> m.setScale(-1f, 1f)
      3 -> m.setRotate(180f)
      4 -> m.setScale(1f, -1f)
      5 -> { m.setRotate(90f); m.postScale(-1f, 1f) }
      6 -> m.setRotate(90f)
      7 -> { m.setRotate(-90f); m.postScale(-1f, 1f) }
      8 -> m.setRotate(-90f)
      else -> return b
    }
    return Bitmap.createBitmap(b, 0, 0, b.width, b.height, m, true)
  }

  // Bilder: ImageDecoder (Android 9+, auch HEIC, AVIF ab 12) beachtet die Drehung; verkleinert schon beim Lesen
  private fun picture(path: String, size: Int): Bitmap {
    val ext = path.substringAfterLast('.', "").lowercase()
    if (size <= 1024 && (ext == "jpg" || ext == "jpeg")) jpegSmall(path, size)?.let { return it }
    if (Build.VERSION.SDK_INT >= 28) {
      val src = ImageDecoder.createSource(File(path))
      return ImageDecoder.decodeBitmap(src) { d, info, _ ->
        val w = info.size.width
        val h = info.size.height
        val k = size.toFloat() / maxOf(w, h)
        if (k < 1f) d.setTargetSize(maxOf(1, (w * k).toInt()), maxOf(1, (h * k).toInt()))
        d.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
      }
    }
    return BitmapFactory.decodeFile(path) ?: throw IllegalStateException("Bild nicht lesbar")
  }

  private fun fit(b: Bitmap, size: Int): Bitmap {
    val k = size.toFloat() / maxOf(b.width, b.height)
    return if (k < 1f) Bitmap.createScaledBitmap(b, maxOf(1, (b.width * k).toInt()), maxOf(1, (b.height * k).toInt()), true) else b
  }
}
