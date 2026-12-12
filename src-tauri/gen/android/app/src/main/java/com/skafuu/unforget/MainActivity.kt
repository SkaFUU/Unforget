package com.skafuu.unforget

import android.Manifest
import android.app.Activity
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.view.View
import androidx.activity.enableEdgeToEdge
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  companion object {
    const val REQ_NOTIFY = 7
    // Tippen auf „Unforget sichert …“: diese Ansicht zeigen (MediaPlugin.takeView)
    @Volatile var pendingView: String? = null
    // Erlaubnis fuer Benachrichtigungen wurde beim Sichern erfragt: nach dem Ja den Dienst starten
    @Volatile var startAfterGrant = false
    const val REQ_MEDIA = 1
    // M16 (1.0): Fotos-Zugriff gerade erteilt – die Oberflaeche fragt das ab (MediaPlugin.mediaAccess) und Rust liest
    // dann sofort ein (vorher sah das erste Einlesen ohne Zugriff nichts; bis zum Neustart blieb die Galerie leer)
    @Volatile var mediaFresh = false

    // Fotos und Videos lesen (nur lesen; Unforget veraendert die Fotos am Handy nicht von selbst)
    fun mediaPerms(): Array<String> = if (Build.VERSION.SDK_INT >= 33) {
      // ACCESS_MEDIA_LOCATION: sonst entfernt Android die GPS-Angaben aus den gelesenen Fotos (Karte, Alben)
      arrayOf(Manifest.permission.READ_MEDIA_IMAGES, Manifest.permission.READ_MEDIA_VIDEO, Manifest.permission.ACCESS_MEDIA_LOCATION)
    } else {
      arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
    }
    // Zugriff da = Fotos lesen erlaubt (ACCESS_MEDIA_LOCATION allein entscheidet nicht)
    fun mediaGranted(a: android.content.Context): Boolean =
      ContextCompat.checkSelfPermission(a, mediaPerms()[0]) == PackageManager.PERMISSION_GRANTED

    private fun prefs(a: android.content.Context) = a.getSharedPreferences("uf-perm", android.content.Context.MODE_PRIVATE)

    // Abfrage zeigen; hat Android sie schon endgueltig abgelehnt (zweimal „Nicht erlauben“), stattdessen die
    // App-Einstellungen oeffnen – dort laesst sich der Zugriff von Hand erlauben
    fun askMedia(a: Activity, settingsIfBlocked: Boolean) {
      val missing = mediaPerms().filter { ContextCompat.checkSelfPermission(a, it) != PackageManager.PERMISSION_GRANTED }
      if (missing.isEmpty()) return
      val asked = prefs(a).getBoolean("mediaAsked", false)
      val blocked = asked && !ActivityCompat.shouldShowRequestPermissionRationale(a, mediaPerms()[0])
      if (blocked && settingsIfBlocked) {
        a.startActivity(android.content.Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.parse("package:" + a.packageName)))
        return
      }
      prefs(a).edit().putBoolean("mediaAsked", true).apply()
      ActivityCompat.requestPermissions(a, missing.toTypedArray(), REQ_MEDIA)
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    Bridge.ctx = applicationContext
    intent?.getStringExtra(Backup.EXTRA_VIEW)?.let { pendingView = it }
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // Inhalt nicht unter Status- und Navigationsleiste (und nicht unter die Tastatur)
    val content = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { v, insets ->
      val b = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime())
      v.setPadding(b.left, b.top, b.right, b.bottom)
      WindowInsetsCompat.CONSUMED
    }
    askMedia(this, false)
    Opened.take(this, intent)
    Shared.take(this, intent)
    Shared.clean(this)
  }

  // „Öffnen mit → Unforget“, waehrend Unforget schon laeuft (launchMode singleTask: dasselbe Fenster)
  override fun onNewIntent(intent: android.content.Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    intent.getStringExtra(Backup.EXTRA_VIEW)?.let { pendingView = it }
    Opened.take(this, intent)
    Shared.take(this, intent)
  }

  // Neue Fotos sofort: solange Unforget im Vordergrund ist, meldet die Mediathek Aenderungen (MediaWatch.kt);
  // beim Zurueckkommen einmal nachsehen
  override fun onResume() {
    super.onResume()
    MediaWatch.start(this)
  }

  override fun onPause() {
    MediaWatch.stop(this)
    super.onPause()
  }

  override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
    super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    if (requestCode == REQ_NOTIFY && startAfterGrant) {
      startAfterGrant = false
      if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) Backup.start(this)
    }
    if (requestCode == REQ_MEDIA && mediaGranted(this)) mediaFresh = true
  }
}
