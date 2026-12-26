package com.skafuu.unforget.tv

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.pm.ApplicationInfo
import android.graphics.Color
import android.net.Uri
import android.net.http.SslError
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.util.Base64
import android.view.KeyEvent
import android.view.WindowManager
import android.view.inputmethod.InputMethodManager
import android.webkit.CookieManager
import android.webkit.JavascriptInterface
import android.webkit.SslErrorHandler
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import org.json.JSONArray
import org.json.JSONObject
import java.security.cert.X509Certificate

/// 1.3 Unforget am Fernseher: eine WebView mit der Fernseher-Seite des eigenen Servers (…/tv/).
/// Einrichtung (Suche im Netz, Adresse, CA bei https) und Meldungen ohne Server: assets/setup.html.
/// Gemerkt wird nur: Adresse (http), ggf. https-Adresse und die CA des Servers. Die Anmeldung ist ein Cookie der WebView.
class MainActivity : Activity() {
    private lateinit var web: WebView
    private val prefs by lazy { getSharedPreferences("uf", Context.MODE_PRIVATE) }
    @Volatile private var cur = ""
    private var pendingCa: X509Certificate? = null
    private var pendingBase = ""
    private var pendingHttps = ""
    private val ui = Handler(Looper.getMainLooper())
    // Ladewächter: ein ausgeschalteter Server-PC antwortet oft gar nicht – sonst bliebe der Bildschirm minutenlang schwarz
    private val stall = Runnable { web.stopLoading(); setup("offline") }

    private val base get() = prefs.getString("base", "") ?: ""
    private val secure get() = prefs.getString("secure", "") ?: ""
    private val ca: X509Certificate? get() = prefs.getString("ca", null)?.let { Net.parseCert(Base64.decode(it, Base64.NO_WRAP)) }
    private val start get() = secure.ifEmpty { base } + "/tv/"

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        if (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0) WebView.setWebContentsDebuggingEnabled(true)
        web = WebView(this)
        web.setBackgroundColor(Color.BLACK)
        web.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            mediaPlaybackRequiresUserGesture = false
            allowFileAccess = false
            allowContentAccess = false
            userAgentString = "$userAgentString UnforgetTV/1.3"
        }
        CookieManager.getInstance().setAcceptCookie(true)
        web.addJavascriptInterface(TvBridge(), "UfTv")
        web.addJavascriptInterface(SetupBridge(), "UfSetup")
        web.webViewClient = Client()
        setContentView(web)
        if (base.isEmpty()) setup() else open()
    }

    private fun open() {
        ui.removeCallbacks(stall)
        ui.postDelayed(stall, 10_000)
        web.loadUrl(start)
    }

    private fun setup(mode: String = "") {
        ui.removeCallbacks(stall)
        web.loadUrl("file:///android_asset/setup.html" + if (mode.isEmpty()) "" else "#$mode")
    }

    private fun origin(u: String): String = Uri.parse(u).let { "${it.scheme}://${it.authority}" }
    private val onAsset get() = cur.startsWith("file:///android_asset/")

    private inner class Client : WebViewClient() {
        override fun onPageStarted(view: WebView, url: String, favicon: android.graphics.Bitmap?) {
            cur = url
        }

        override fun onPageFinished(view: WebView, url: String) {
            ui.removeCallbacks(stall)
        }

        // nur der eigene Server und die Einrichtungsseite
        override fun shouldOverrideUrlLoading(view: WebView, req: WebResourceRequest): Boolean {
            val u = req.url.toString()
            if (u.startsWith("file:///android_asset/")) return false
            val ok = base.isNotEmpty() && (origin(u) == origin(base) || (secure.isNotEmpty() && origin(u) == origin(secure)))
            return !ok
        }

        override fun onReceivedError(view: WebView, req: WebResourceRequest, err: WebResourceError) {
            if (req.isForMainFrame && !req.url.toString().startsWith("file:")) setup("offline")
        }

        override fun onReceivedHttpError(view: WebView, req: WebResourceRequest, resp: WebResourceResponse) {
            // Server ohne Fernseher-Seite (vor 1.3)
            if (req.isForMainFrame && resp.statusCode == 404) setup("old")
        }

        // https mit eigener CA: nur Zertifikate, die die gemerkte CA unterschrieben hat
        @SuppressLint("WebViewClientOnReceivedSslError")
        override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, err: SslError) {
            val c = ca
            val sameHost = secure.isNotEmpty() && origin(err.url) == origin(secure)
            if (c != null && sameHost && Net.trusted(err, c)) handler.proceed()
            else {
                handler.cancel()
                setup("cert")
            }
        }
    }

    // Zurück-Taste: erst die Seite fragen (Vollbild → Raster → Startseite), sonst App schließen
    override fun dispatchKeyEvent(e: KeyEvent): Boolean {
        if (e.keyCode == KeyEvent.KEYCODE_BACK) {
            if (e.action == KeyEvent.ACTION_UP) {
                val fn = if (onAsset) "window.setupBack" else "window.tvBack"
                web.evaluateJavascript("($fn ? $fn() : false)") { r -> if (r != "true") finish() }
            }
            return true
        }
        return super.dispatchKeyEvent(e)
    }

    override fun onPause() {
        super.onPause()
        CookieManager.getInstance().flush()
        web.onPause()
    }

    override fun onResume() {
        super.onResume()
        web.onResume()
    }

    override fun onDestroy() {
        ui.removeCallbacks(stall)
        web.destroy()
        super.onDestroy()
    }

    private fun js(code: String) = runOnUiThread { web.evaluateJavascript(code, null) }

    /// Brücke der Fernseher-Seite (ui/tv/tv.js)
    inner class TvBridge {
        @JavascriptInterface
        fun deviceName(): String = Settings.Global.getString(contentResolver, "device_name") ?: Build.MODEL

        @JavascriptInterface
        fun changeServer() = runOnUiThread { setup("change") }

        @JavascriptInterface
        fun paired() = runOnUiThread { CookieManager.getInstance().flush() }

        /// am Handy/PC abgemeldet: zwischengespeicherte Bilder weg (sonst zeigt die Diashow sie weiter)
        @JavascriptInterface
        fun signedOut() = runOnUiThread { web.clearCache(true) }

        @JavascriptInterface
        fun keepScreenOn(on: Boolean) = runOnUiThread {
            if (on) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }

        @JavascriptInterface
        fun exit() = runOnUiThread { finish() }
    }

    /// Brücke der Einrichtungsseite (assets/setup.html) – nur dort nutzbar
    inner class SetupBridge {
        private fun bg(f: () -> Unit) {
            if (onAsset) Thread(f).start()
        }

        @JavascriptInterface
        fun current(): String = if (onAsset) base else ""

        @JavascriptInterface
        fun scan() = bg {
            val list = Net.scan(this@MainActivity)
            js("onScan(${JSONArray(list)})")
        }

        /// Adresse prüfen: Unforget? https an? → CA laden, Fingerabdruck zeigen
        @JavascriptInterface
        fun probe(input: String) = bg {
            val b = Net.normalize(input)
            val info = b?.let { Net.info(it) }
            val r = JSONObject()
            if (b == null || info == null) {
                r.put("ok", false)
            } else {
                r.put("ok", true).put("base", b).put("version", info.optString("version"))
                pendingBase = b
                pendingCa = null
                pendingHttps = ""
                val port = info.optInt("https", 0)
                if (port > 0) {
                    val c = Net.get("$b/unforget-ca.crt")?.let { Net.parseCert(it) }
                    if (c != null) {
                        pendingCa = c
                        pendingHttps = "https://" + Uri.parse(b).host + ":" + port
                        r.put("fp", Net.fingerprint(c))
                    }
                }
            }
            js("onProbe($r)")
        }

        /// Server übernehmen; sicher = über https mit der eben geladenen CA
        @JavascriptInterface
        fun use(sicher: Boolean) = runOnUiThread {
            if (!onAsset || pendingBase.isEmpty()) return@runOnUiThread
            val c = pendingCa
            val e = prefs.edit().putString("base", pendingBase)
            if (sicher && c != null) {
                e.putString("secure", pendingHttps).putString("ca", Base64.encodeToString(c.encoded, Base64.NO_WRAP))
            } else {
                e.remove("secure").remove("ca")
            }
            e.apply()
            open()
        }

        /// Erneut versuchen: ist https inzwischen aus, ohne weiter (http bleibt immer erreichbar)
        @JavascriptInterface
        fun retry() = bg {
            if (secure.isNotEmpty()) {
                val info = Net.info(base)
                if (info != null && info.optInt("https", 0) == 0) prefs.edit().remove("secure").remove("ca").apply()
            }
            runOnUiThread { open() }
        }

        @JavascriptInterface
        fun forget() = runOnUiThread {
            if (!onAsset) return@runOnUiThread
            prefs.edit().clear().apply()
            CookieManager.getInstance().removeAllCookies(null)
        }

        @JavascriptInterface
        fun keyboard() = runOnUiThread {
            (getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).showSoftInput(web, 0)
        }

        @JavascriptInterface
        fun exit() = runOnUiThread { finish() }
    }
}
