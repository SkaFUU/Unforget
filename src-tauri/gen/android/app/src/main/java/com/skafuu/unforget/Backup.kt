package com.skafuu.unforget

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.app.job.JobScheduler
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.provider.MediaStore
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.work.Constraints
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkInfo
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import org.json.JSONObject
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

// Sichern im Hintergrund (0.3.0, wie bei Google Fotos, abschaltbar unter „Sichern“):
//  - Waehrend einer Uebertragung laeuft ein Dienst (Foreground-Service Typ dataSync) mit der dauerhaften Benachrichtigung
//    „Unforget sichert … x von y“ (Tippen oeffnet „Sichern“, Knopf „Anhalten“). Nur solange uebertragen wird, haelt er
//    das Handy wach (Teil-Wachsperre) und das WLAN schnell (WLAN-Sperre); danach endet er von selbst.
//  - WorkManager plant das Weitermachen: alle 15 Minuten, wenn die Bedingungen passen (WLAN bzw. Ladekabel nach den
//    Einstellungen), auch nach einem Neustart des Handys (WorkManager plant dann selbst neu) und wenn das WLAN wiederkommt.
//  - Neues Foto (1.6): Android selbst weckt den PhotoWatchWorker, sobald sich die Mediathek aendert (kein Dienst, keine
//    dauerhafte Verbindung). Er bestellt sofort das Senden und stellt sich neu auf. Ohne passendes Netz bzw. Ladekabel
//    wartet Android mit dem Wecken, bis es passt.
//  - Ohne Fenster startet der Worker die App ueber JNI (Native.kt) – dieselbe App wie mit Fenster.
//  - Ohne erlaubte Benachrichtigungen laeuft nichts im Hintergrund (nichts ohne sichtbare Benachrichtigung).
object Backup {
  const val CHANNEL = "uf-backup"
  const val NOTE_ID = 4711
  const val ACTION_PAUSE = "com.skafuu.unforget.BACKUP_PAUSE"
  const val EXTRA_VIEW = "uf_view"
  private const val WORK = "uf-backup"
  private const val WORK_NOW = "uf-backup-now"
  private const val WATCH = "uf-photo-watch"
  private const val SEND = "uf-photo-send"
  const val PHOTO = "photo"
  private const val PREFS = "uf-backup"
  // neues Foto gemeldet, vom laufenden Worker noch nicht abgefragt
  @Volatile var fresh = false
  // laufende BackupWorker: solange einer die Uebertragung begleitet, braucht es keinen zweiten
  val workers = AtomicInteger(0)

  fun channel(ctx: Context) {
    if (Build.VERSION.SDK_INT < 26) return
    val nm = ctx.getSystemService(NotificationManager::class.java)
    if (nm.getNotificationChannel(CHANNEL) != null) return
    val de = isGerman()
    val ch = NotificationChannel(CHANNEL, if (de) "Sichern" else "Backup", NotificationManager.IMPORTANCE_LOW)
    ch.description = if (de) "Fortschritt, solange Fotos und Dateien zum PC gesichert werden" else "Progress while photos and files are backed up to the PC"
    ch.setShowBadge(false)
    nm.createNotificationChannel(ch)
  }

  private fun isGerman() = java.util.Locale.getDefault().language == "de"

  // Benachrichtigungen erlaubt? (Android 13+: Berechtigung; sonst: nicht abgeschaltet)
  fun notifyAllowed(ctx: Context): Boolean {
    val perm = Build.VERSION.SDK_INT < 33 || ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
    return perm && NotificationManagerCompat.from(ctx).areNotificationsEnabled()
  }

  // bremst die Akku-Optimierung das Sichern? (nicht auf der Ausnahmeliste)
  fun batteryOptimized(ctx: Context): Boolean {
    val pm = ctx.getSystemService(Context.POWER_SERVICE) as PowerManager
    return !pm.isIgnoringBatteryOptimizations(ctx.packageName)
  }

  fun state(ctx: Context): JSONObject {
    val asked = ctx.getSharedPreferences(PREFS, 0).getBoolean("notifyAsked", false)
    val notify = when {
      notifyAllowed(ctx) -> "granted"
      Build.VERSION.SDK_INT >= 33 && !asked -> "ask"
      else -> "denied"
    }
    return JSONObject().put("android", true).put("notify", notify).put("battery", batteryOptimized(ctx)).put("sdk", Build.VERSION.SDK_INT)
      .put("service", BackupService.active)
  }

  fun markAsked(ctx: Context) = ctx.getSharedPreferences(PREFS, 0).edit().putBoolean("notifyAsked", true).apply()

  // Benachrichtigung aus dem Stand der App (Native.status): „Unforget sichert … 568 von 786 · noch ca. 2 min“
  fun build(ctx: Context, st: JSONObject?): Notification {
    channel(ctx)
    val de = isGerman()
    val sent = st?.optLong("sent") ?: 0L
    val total = st?.optLong("total") ?: 0L
    val eta = if (st != null && !st.isNull("eta")) st.optLong("eta") else -1L
    val text = when {
      total <= 0 -> if (de) "Wird vorbereitet …" else "Preparing …"
      else -> {
        val nf = java.text.NumberFormat.getIntegerInstance()
        val base = if (de) "${nf.format(sent)} von ${nf.format(total)}" else "${nf.format(sent)} of ${nf.format(total)}"
        if (eta > 0) base + " · " + (if (de) "noch ca. " else "about ") + dur(eta, de) + (if (de) "" else " left") else base
      }
    }
    // 0.4: Dateien übertragen („Dateien“, „Teilen → Unforget“): eigener Titel, Tippen öffnet „Dateien“
    val files = st?.optString("state") == "files"
    val open = PendingIntent.getActivity(ctx, 1, Intent(ctx, MainActivity::class.java).putExtra(EXTRA_VIEW, if (files) "files" else "backup")
      .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    val pause = PendingIntent.getService(ctx, 2, Intent(ctx, BackupService::class.java).setAction(ACTION_PAUSE), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    val b = NotificationCompat.Builder(ctx, CHANNEL)
      .setSmallIcon(R.drawable.ic_backup)
      .setContentTitle(if (files) (if (de) "Unforget überträgt Dateien …" else "Unforget is transferring files …") else if (de) "Unforget sichert …" else "Unforget is backing up …")
      .setContentText(text)
      .setOngoing(true)
      .setOnlyAlertOnce(true)
      .setSilent(true)
      .setCategory(NotificationCompat.CATEGORY_PROGRESS)
      .setContentIntent(open)
      .addAction(0, if (files) (if (de) "Abbrechen" else "Cancel") else if (de) "Anhalten" else "Pause", pause)
    if (total > 0) b.setProgress(100, (100 * sent / total).toInt().coerceIn(0, 100), false) else b.setProgress(0, 0, true)
    if (Build.VERSION.SDK_INT >= 31) b.setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
    return b.build()
  }

  private fun dur(s: Long, de: Boolean): String = when {
    s < 90 -> "$s s"
    s < 5400 -> "${(s + 30) / 60} min"
    else -> "${s / 3600} h ${(s % 3600) / 60} min"
  }

  // Uebertragung beginnt (aus der App): Dienst starten. Geht das gerade nicht (App im Hintergrund, Android 12+),
  // uebernimmt der Worker (mit gewoehnlicher Benachrichtigung). Ohne erlaubte Benachrichtigungen: nichts.
  fun start(ctx: Context, fallback: Boolean = true): String {
    if (!notifyAllowed(ctx)) return "nonotify"
    if (BackupService.active) return "running"
    if (fallback && workers.get() > 0 && !MediaWatch.foreground) return "worker"
    return try {
      ContextCompat.startForegroundService(ctx, Intent(ctx, BackupService::class.java))
      "service"
    } catch (e: Throwable) {
      if (fallback) enqueueNow(ctx)
      "worker"
    }
  }

  private fun constraints(ctx: Context): Constraints {
    val p = ctx.getSharedPreferences(PREFS, 0)
    return Constraints.Builder()
      .setRequiredNetworkType(if (p.getBoolean("wifi", true)) NetworkType.UNMETERED else NetworkType.CONNECTED)
      .setRequiresCharging(p.getBoolean("charging", false))
      .build()
  }

  // nach den Einstellungen planen (aus der App beim Start und bei jeder Aenderung)
  fun schedule(ctx: Context, on: Boolean, wifi: Boolean, charging: Boolean) {
    ctx.getSharedPreferences(PREFS, 0).edit().putBoolean("on", on).putBoolean("wifi", wifi).putBoolean("charging", charging).apply()
    val wm = WorkManager.getInstance(ctx)
    if (!on) {
      wm.cancelUniqueWork(WORK)
      wm.cancelUniqueWork(WORK_NOW)
      wm.cancelUniqueWork(WATCH)
      wm.cancelUniqueWork(SEND)
      return
    }
    val req = PeriodicWorkRequestBuilder<BackupWorker>(15, TimeUnit.MINUTES).setConstraints(constraints(ctx)).build()
    wm.enqueueUniquePeriodicWork(WORK, ExistingPeriodicWorkPolicy.UPDATE, req)
    // nur bei geaenderten Bedingungen neu aufstellen (schedule laeuft bei jedem Start, auch ohne Fenster)
    val p = ctx.getSharedPreferences(PREFS, 0)
    val key = "$wifi/$charging"
    val same = p.getString("watchKey", null) == key
    p.edit().putString("watchKey", key).apply()
    watch(ctx, if (same) ExistingWorkPolicy.KEEP else ExistingWorkPolicy.REPLACE)
    // schon bestellte Auftraege warten sonst weiter auf die alten Bedingungen (z. B. aufs Ladekabel) und halten mit KEEP
    // jedes neue Foto auf. Nur wartende ersetzen: ohne wartendes Foto gibt es nichts zu senden.
    Thread {
      try {
        if (!same && waiting(wm, SEND)) sendPhotos(ctx, ExistingWorkPolicy.REPLACE)
        if (!same && waiting(wm, WORK_NOW)) enqueueNow(ctx)
        ensureWatch(ctx)
      } catch (e: Throwable) { android.util.Log.w("Unforget", "schedule: $e") }
    }.start()
  }

  // bestellt, aber gerade nicht am Laufen. Nicht im Hauptfaden aufrufen
  private fun states(wm: WorkManager, name: String) = wm.getWorkInfosForUniqueWork(name).get().map { it.state }
  private fun waiting(wm: WorkManager, name: String): Boolean {
    val st = states(wm, name)
    return WorkInfo.State.RUNNING !in st && (WorkInfo.State.ENQUEUED in st || WorkInfo.State.BLOCKED in st)
  }

  // auf das naechste Foto warten: Android weckt 2 s nach der letzten Aenderung, bei einer Serie spaetestens nach 10 s
  fun watch(ctx: Context, policy: ExistingWorkPolicy) {
    val c = Constraints.Builder(constraints(ctx))
      .addContentUriTrigger(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, true)
      .addContentUriTrigger(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, true)
      .setTriggerContentUpdateDelay(2, TimeUnit.SECONDS)
      .setTriggerContentMaxDelay(10, TimeUnit.SECONDS)
      .build()
    WorkManager.getInstance(ctx).enqueueUniqueWork(WATCH, policy, OneTimeWorkRequestBuilder<PhotoWatchWorker>().setConstraints(c).build())
  }

  // Steht der Weckauftrag wirklich bei Android? Startet ein Foto den Prozess, bricht WorkManager den ausgeloesten Auftrag
  // ab und fuehrt ihn nur noch in der eigenen Liste; ohne neues Aufstellen weckt dann nichts mehr. true: neu aufgestellt
  fun ensureWatch(ctx: Context): Boolean {
    if (!enabled(ctx)) return false
    val running = WorkInfo.State.RUNNING in states(WorkManager.getInstance(ctx), WATCH) // stellt sich gerade selbst neu auf
    if (running || watchRegistered(ctx)) return false
    watch(ctx, ExistingWorkPolicy.REPLACE)
    return true
  }

  private fun watchRegistered(ctx: Context): Boolean {
    var js = ctx.getSystemService(Context.JOB_SCHEDULER_SERVICE) as JobScheduler
    if (Build.VERSION.SDK_INT >= 34) js = js.forNamespace("androidx.work.systemjobscheduler") // Namensraum von WorkManager
    return js.allPendingJobs.any { it.triggerContentUris != null }
  }

  // neues Foto: gleich senden. Laeuft das Senden schon, nimmt es das Foto mit (fresh)
  fun sendPhotos(ctx: Context, policy: ExistingWorkPolicy = ExistingWorkPolicy.KEEP) {
    fresh = true
    val req = OneTimeWorkRequestBuilder<BackupWorker>().setConstraints(constraints(ctx)).setInputData(workDataOf(PHOTO to true)).build()
    WorkManager.getInstance(ctx).enqueueUniqueWork(SEND, policy, req)
  }

  // neues Foto im Hintergrund. Wurde das Senden mittendrin beendet (App weggewischt), legt Android den Auftrag 30 s und
  // laenger zurueck; mit KEEP wartete das neue Foto dahinter. Ein wartender Auftrag wird deshalb durch einen frischen ersetzt.
  fun photoArrived(ctx: Context) =
    sendPhotos(ctx, if (waiting(WorkManager.getInstance(ctx), SEND)) ExistingWorkPolicy.REPLACE else ExistingWorkPolicy.KEEP)

  // Stand der Mediathek (ab Android 11, sonst -1)
  fun mediaGen(ctx: Context): Long =
    if (Build.VERSION.SDK_INT < 30) -1 else try { MediaStore.getGeneration(ctx, MediaStore.VOLUME_EXTERNAL_PRIMARY) } catch (e: Throwable) { -1 }

  // bis zu diesem Stand ist das Senden durch
  fun markSent(ctx: Context, gen: Long) = ctx.getSharedPreferences(PREFS, 0).edit().putLong("sentGen", gen).apply()

  // Unforget wurde im Hintergrund gestartet. Nach dem Wegwischen aus der App-Uebersicht haelt WorkManager das fuer ein
  // erzwungenes Beenden und stellt beim naechsten Start alles neu auf; der Weckruf fuer das Foto, das ihn ausgeloest hat,
  // geht dabei verloren. Deshalb hier selbst nachsehen, ob seit dem letzten Senden etwas dazugekommen ist.
  fun catchUp(ctx: Context) {
    if (!enabled(ctx)) return
    // der ausgeloeste Weckauftrag steht hier noch bei Android, wird aber gleich abgebrochen: immer neu aufstellen
    if (WorkInfo.State.RUNNING !in states(WorkManager.getInstance(ctx), WATCH)) watch(ctx, ExistingWorkPolicy.REPLACE)
    val gen = mediaGen(ctx)
    if (gen < 0 || gen != ctx.getSharedPreferences(PREFS, 0).getLong("sentGen", -1)) photoArrived(ctx)
  }
  fun enabled(ctx: Context) = ctx.getSharedPreferences(PREFS, 0).getBoolean("on", false)

  // gleich weitermachen (Dienst ging nicht, Zeit des Workers um, Zeitlimit von Android): sobald die Bedingungen passen
  fun enqueueNow(ctx: Context, delayMin: Long = 0) {
    if (!enabled(ctx)) return
    val b = OneTimeWorkRequestBuilder<BackupWorker>().setConstraints(constraints(ctx))
    if (delayMin > 0) b.setInitialDelay(delayMin, TimeUnit.MINUTES)
    WorkManager.getInstance(ctx).enqueueUniqueWork(WORK_NOW, ExistingWorkPolicy.REPLACE, b.build())
  }
}

// Dienst waehrend einer Uebertragung: Benachrichtigung mit Fortschritt, Wach- und WLAN-Sperre; endet, sobald nichts mehr
// uebertragen wird (die Sperren gehen mit). „Anhalten“ pausiert das Sichern (in „Sichern“ wieder einschalten).
class BackupService : Service() {
  companion object {
    @Volatile var active = false
  }
  private val h = Handler(Looper.getMainLooper())
  private var wake: PowerManager.WakeLock? = null
  private var wifi: WifiManager.WifiLock? = null
  private var idle = 0
  private var lastText = ""

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    if (intent?.action == Backup.ACTION_PAUSE) {
      // eigener Faden: ensure wartet, falls die App gerade hochfaehrt, und der Start braucht den Hauptfaden
      val ctx = applicationContext
      Thread { try { Native.ensure(ctx); Native.pause() } catch (e: Throwable) {} }.start()
      stopNow()
      return START_NOT_STICKY
    }
    val n = Backup.build(this, null)
    if (Build.VERSION.SDK_INT >= 29) startForeground(Backup.NOTE_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC) else startForeground(Backup.NOTE_ID, n)
    active = true
    if (wake == null) {
      wake = (getSystemService(Context.POWER_SERVICE) as PowerManager).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "unforget:backup").apply { setReferenceCounted(false); acquire(15 * 60 * 1000L) }
    }
    if (wifi == null) {
      @Suppress("DEPRECATION")
      val mode = if (Build.VERSION.SDK_INT >= 29) WifiManager.WIFI_MODE_FULL_LOW_LATENCY else WifiManager.WIFI_MODE_FULL_HIGH_PERF
      wifi = (applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager).createWifiLock(mode, "unforget:backup").apply { setReferenceCounted(false); acquire() }
    }
    idle = 0
    h.removeCallbacks(poll)
    h.post(poll)
    return START_NOT_STICKY
  }

  private val poll = object : Runnable {
    override fun run() {
      val st = try { JSONObject(Native.status()) } catch (e: Throwable) { null }
      if (st?.optBoolean("running") == true) {
        idle = 0
        val n = Backup.build(this@BackupService, st)
        val key = "${st.optLong("sent")}/${st.optLong("total")}/${st.opt("eta")}"
        if (key != lastText) {
          lastText = key
          NotificationManagerCompat.from(this@BackupService).let { if (Backup.notifyAllowed(this@BackupService)) it.notify(Backup.NOTE_ID, n) }
        }
        // Wachsperre mit Zeitlimit immer wieder verlaengern (endet sicher, falls etwas haengt)
        wake?.acquire(15 * 60 * 1000L)
      } else if (++idle >= 3) {
        // seit 6 s nichts mehr zu uebertragen: fertig
        stopNow()
        return
      }
      h.postDelayed(this, 2000)
    }
  }

  // Android 15: dataSync hoechstens 6 Stunden am Tag. Sauber anhalten, spaeter weiter (WorkManager)
  override fun onTimeout(startId: Int, fgsType: Int) {
    val until = System.currentTimeMillis() + 15 * 60 * 1000L
    try { Native.timeout(until) } catch (e: Throwable) {}
    Backup.enqueueNow(this, 15)
    stopNow()
  }

  private fun stopNow() {
    h.removeCallbacks(poll)
    active = false
    try { wake?.release() } catch (e: Throwable) {}
    try { wifi?.release() } catch (e: Throwable) {}
    wake = null
    wifi = null
    if (Build.VERSION.SDK_INT >= 24) stopForeground(STOP_FOREGROUND_REMOVE) else @Suppress("DEPRECATION") stopForeground(true)
    stopSelf()
  }

  override fun onDestroy() {
    h.removeCallbacks(poll)
    active = false
    try { wake?.release() } catch (e: Throwable) {}
    try { wifi?.release() } catch (e: Throwable) {}
    super.onDestroy()
  }
}

// Android hat ein neues (oder geaendertes) Foto gemeldet: wieder aufstellen und das Senden bestellen. Dauert
// Millisekunden, startet die App nicht. APPEND_OR_REPLACE: ein REPLACE wuerde diesen Worker selbst abbrechen.
class PhotoWatchWorker(ctx: Context, params: WorkerParameters) : Worker(ctx, params) {
  override fun doWork(): Result {
    val ctx = applicationContext
    if (!Backup.enabled(ctx)) return Result.success()
    Backup.watch(ctx, ExistingWorkPolicy.APPEND_OR_REPLACE)
    // im Vordergrund meldet MediaWatch das Foto schon selbst
    if (!MediaWatch.foreground) Backup.photoArrived(ctx)
    return Result.success()
  }
}

// WorkManager: nach Neustart, WLAN zurueck, alle 15 Minuten (nach den Einstellungen). Startet die App ohne Fenster,
// stoesst einen Abgleich an und begleitet ihn: mit dem Dienst, wenn Android ihn erlaubt, sonst mit einer gewoehnlichen
// Benachrichtigung (WorkManager haelt dann selbst Netz und Wachsperre, hoechstens 10 Minuten; danach gleich weiter).
// Mit PHOTO (neues Foto): nur senden, wenn wirklich etwas Neues da ist, und gleich wieder aufhoeren.
class BackupWorker(ctx: Context, params: WorkerParameters) : Worker(ctx, params) {
  override fun doWork(): Result {
    if (!Backup.enabled(applicationContext)) return Result.success()
    Backup.workers.incrementAndGet()
    try {
      return work(applicationContext, inputData.getBoolean(Backup.PHOTO, false))
    } finally {
      Backup.workers.decrementAndGet()
    }
  }

  private fun work(ctx: Context, photo: Boolean): Result {
    var gen = -1L
    try {
      Native.ensure(ctx)
      Backup.fresh = false
      gen = Backup.mediaGen(ctx)
      if (photo) Native.mediaChanged() else Native.kick()
    } catch (e: Throwable) {
      return Result.retry()
    }
    val t0 = System.currentTimeMillis()
    val step = if (photo) 1000L else 2000L
    var lastRun = t0
    var idle = 0
    var seen = 0
    var shown = false
    var running = false
    while (!isStopped && System.currentTimeMillis() - t0 < 9 * 60 * 1000L) {
      Thread.sleep(step)
      if (Backup.fresh) {
        Backup.fresh = false
        gen = Backup.mediaGen(ctx)
        idle = 0
        try { Native.mediaChanged() } catch (e: Throwable) {}
      }
      val st = try { JSONObject(Native.status()) } catch (e: Throwable) { null }
      running = st?.optBoolean("running") == true
      if (running) {
        idle = 0
        lastRun = System.currentTimeMillis()
        // ein einzelnes Foto ist in Sekunden weg: erst melden, wenn es laenger dauert
        if (photo && ++seen < 5) continue
        // laeuft der Dienst nicht, zeigen wir den Fortschritt selbst (nichts ohne sichtbare Benachrichtigung)
        if (!BackupService.active) {
          if (!shown && Backup.start(ctx, false) == "service") continue
          if (Backup.notifyAllowed(ctx)) {
            NotificationManagerCompat.from(ctx).notify(Backup.NOTE_ID, Backup.build(ctx, st))
            shown = true
          }
        }
      } else if (st?.optBoolean("pending") == true && System.currentTimeMillis() - lastRun < 60 * 1000L) {
        // die App faehrt noch hoch, fragt die Mediathek ab oder beginnt gerade den Abgleich
        idle = 0
      } else if (++idle >= 5) {
        break
      }
    }
    if (shown && !BackupService.active) NotificationManagerCompat.from(ctx).cancel(Backup.NOTE_ID)
    // war der Weckauftrag weg, hat auch niemand Fotos gemeldet, die seither dazugekommen sind
    try { if (Backup.ensureWatch(ctx) && Backup.mediaGen(ctx) != gen) Backup.fresh = true } catch (e: Throwable) { android.util.Log.w("Unforget", "watch: $e") }
    if (isStopped) return Result.success() // Netz weg: WorkManager plant selbst neu
    // erst jetzt: ein abgebrochenes Senden holt catchUp beim naechsten Start nach
    if (photo) Backup.markSent(ctx, gen)
    // Zeit um, aber noch etwas offen: gleich weiter
    if (running && !BackupService.active) Backup.enqueueNow(ctx)
    // Foto genau zum Schluss: noch ein Durchgang
    else if (Backup.fresh) Backup.sendPhotos(ctx, ExistingWorkPolicy.APPEND_OR_REPLACE)
    return Result.success()
  }
}
