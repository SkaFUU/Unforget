# Add project specific ProGuard rules here.
# You can control the set of applied configuration files using the
# proguardFiles setting in build.gradle.
#
# For more details, see
#   http://developer.android.com/guide/developing/tools/proguard.html

# If your project uses WebView with JS, uncomment the following
# and specify the fully qualified class name to the JavaScript interface
# class:
#-keepclassmembers class fqcn.of.javascript.interface.for.webview {
#   public *;
#}

# Uncomment this to preserve the line number information for
# debugging stack traces.
#-keepattributes SourceFile,LineNumberTable

# If you keep the line number information, uncomment this to
# hide the original source file name.
#-renamesourcefileattribute SourceFile

-keepattributes SourceFile,LineNumberTable
# Sichern im Hintergrund: Rust ruft Bridge.call und die Native-Methoden ueber JNI mit Namen auf (android_bg.rs)
-keep class com.skafuu.unforget.Bridge { *; }
-keep class com.skafuu.unforget.Native { *; }

# WorkManager (Sichern im Hintergrund): Room erzeugt seine Datenbank per Reflexion ueber den leeren Konstruktor
# (WorkDatabase_Impl.<init>()). Ohne diese Regeln entfernt R8 ihn im Release und die App stuerzt beim Start ab
# (androidx.startup.InitializationProvider -> NoSuchMethodException, 0.3.0 vom 24.11.).
-keep class * extends androidx.room.RoomDatabase { <init>(); }
-keep class androidx.work.impl.WorkDatabase_Impl { *; }
-keep class androidx.work.impl.** { *; }
-keep class * extends androidx.work.ListenableWorker { <init>(android.content.Context, androidx.work.WorkerParameters); }
