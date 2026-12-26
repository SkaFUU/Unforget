# Brücken für die Seite (addJavascriptInterface): Namen müssen bleiben
-keepclassmembers class com.skafuu.unforget.tv.** {
    @android.webkit.JavascriptInterface <methods>;
}
