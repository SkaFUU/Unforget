package com.skafuu.unforget

import android.content.Context
import android.graphics.Paint
import android.graphics.RectF
import android.os.Bundle
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.print.PageRange
import android.print.PrintAttributes
import android.print.PrintDocumentAdapter
import android.print.PrintDocumentInfo
import android.print.pdf.PrintedPdfDocument
import java.io.FileOutputStream

// 1.2 P13 Fotos drucken: ein Druckauftrag, ein Foto je Seite, an die Seite angepasst. Android legt Hoch/Quer je
// Auftrag fest – passt ein Foto nicht dazu, wird es auf der Seite um 90° gedreht und füllt sie so trotzdem.
// Dekodiert mit Device.picture (ImageDecoder: beachtet die EXIF-Drehung, auch HEIC), verkleinert auf etwa 300 dpi
// der Seite (sonst reicht der Speicher bei großen Fotos nicht). Die Seiten entstehen in einem eigenen Thread.
class PhotoPrint(private val ctx: Context, private val paths: List<String>, private val name: String) : PrintDocumentAdapter() {
  private var attrs: PrintAttributes? = null
  private val main = Handler(Looper.getMainLooper())

  override fun onLayout(old: PrintAttributes?, new: PrintAttributes, cancel: CancellationSignal, cb: LayoutResultCallback, extras: Bundle?) {
    if (cancel.isCanceled) { cb.onLayoutCancelled(); return }
    attrs = new
    val info = PrintDocumentInfo.Builder(name).setContentType(PrintDocumentInfo.CONTENT_TYPE_PHOTO).setPageCount(paths.size).build()
    cb.onLayoutFinished(info, new != old)
  }

  override fun onWrite(pages: Array<out PageRange>, dest: ParcelFileDescriptor, cancel: CancellationSignal, cb: WriteResultCallback) {
    val a = attrs ?: run { cb.onWriteFailed("keine Seitengröße"); return }
    Thread {
      val doc = PrintedPdfDocument(ctx, a)
      try {
        val paint = Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG)
        for ((i, p) in paths.withIndex()) {
          if (cancel.isCanceled) { main.post { cb.onWriteCancelled() }; return@Thread }
          val page = doc.startPage(i)
          try { draw(page.canvas, RectF(doc.pageContentRect), p, paint) } catch (e: Throwable) { /* nicht lesbar: leere Seite */ }
          doc.finishPage(page)
        }
        FileOutputStream(dest.fileDescriptor).use { doc.writeTo(it) }
        main.post { cb.onWriteFinished(arrayOf(PageRange.ALL_PAGES)) }
      } catch (e: Throwable) {
        main.post { cb.onWriteFailed(e.message ?: e.toString()) }
      } finally {
        doc.close()
      }
    }.start()
  }

  private fun draw(c: android.graphics.Canvas, r: RectF, path: String, paint: Paint) {
    // Seite in Punkten (1/72 Zoll) → etwa 300 dpi für die längere Seite
    val px = (maxOf(r.width(), r.height()) / 72f * 300f).toInt().coerceIn(1200, 4800)
    val b = Device.picture(path, px)
    try {
      val rot = b.width != b.height && (b.width > b.height) != (r.width() > r.height())
      val bw = if (rot) b.height else b.width
      val bh = if (rot) b.width else b.height
      val k = minOf(r.width() / bw, r.height() / bh)
      val dw = b.width * k
      val dh = b.height * k
      c.save()
      c.translate(r.centerX(), r.centerY())
      if (rot) c.rotate(90f)
      c.drawBitmap(b, null, RectF(-dw / 2, -dh / 2, dw / 2, dh / 2), paint)
      c.restore()
    } finally {
      b.recycle()
    }
  }
}
