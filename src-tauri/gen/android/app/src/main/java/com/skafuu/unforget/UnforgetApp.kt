package com.skafuu.unforget

import android.app.ActivityManager
import android.app.Application

// Start des Prozesses, mit oder ohne Fenster
class UnforgetApp : Application() {
  override fun onCreate() {
    super.onCreate()
    // mit Fenster meldet MediaWatch neue Fotos selbst
    val me = ActivityManager.RunningAppProcessInfo()
    ActivityManager.getMyMemoryState(me)
    if (me.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND) return
    Thread { try { Backup.catchUp(this) } catch (e: Throwable) { android.util.Log.w("Unforget", "catchUp: $e") } }.start()
  }
}