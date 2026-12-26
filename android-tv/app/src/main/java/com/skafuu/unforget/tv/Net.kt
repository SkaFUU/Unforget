package com.skafuu.unforget.tv

import android.content.Context
import android.net.ConnectivityManager
import android.net.http.SslCertificate
import android.net.http.SslError
import android.os.Build
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.net.HttpURLConnection
import java.net.Inet4Address
import java.net.URL
import java.security.MessageDigest
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/// Netz: Server im Heimnetz finden, prüfen, CA laden und Zertifikate gegen die gemerkte CA prüfen.
/// Alles schonend: die Suche läuft nur bei der Einrichtung, je Adresse eine kleine Anfrage (/tv/info).
object Net {
    const val PORT = 8080

    /// kleine GET-Anfrage; null bei Fehler
    fun get(url: String, connectMs: Int = 1500, readMs: Int = 3000, max: Int = 64 * 1024): ByteArray? = try {
        val c = URL(url).openConnection() as HttpURLConnection
        c.connectTimeout = connectMs
        c.readTimeout = readMs
        c.instanceFollowRedirects = false
        c.useCaches = false
        try {
            if (c.responseCode != 200) null
            else c.inputStream.use { s ->
                val out = java.io.ByteArrayOutputStream()
                val buf = ByteArray(8192)
                while (true) {
                    val n = s.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    if (out.size() > max) return null
                }
                out.toByteArray()
            }
        } finally {
            c.disconnect()
        }
    } catch (_: Exception) {
        null
    }

    /// /tv/info eines Servers (http://host:port); null = kein Unforget mit Fernseher-Seite
    fun info(base: String, connectMs: Int = 1500): JSONObject? {
        val b = get("$base/tv/info", connectMs, 3000) ?: return null
        return try {
            JSONObject(String(b, Charsets.UTF_8)).takeIf { it.optString("app") == "unforget" }
        } catch (_: Exception) {
            null
        }
    }

    /// Eingabe → http-Adresse: „192.168.1.5“, „nas:8080“, „http://…“; https-Adressen werden auf http umgestellt
    /// (die CA kommt über http, die sichere Verbindung danach über die Antwort von /tv/info)
    fun normalize(input: String): String? {
        var s = input.trim().trimEnd('/')
        if (s.isEmpty()) return null
        s = s.removePrefix("http://").removePrefix("https://")
        s = s.substringBefore('/')
        if (!Regex("^[A-Za-z0-9.\\-\\[\\]:]+$").matches(s)) return null
        val hasPort = Regex(":\\d+$").containsMatchIn(s) && !s.endsWith("]")
        return "http://" + (if (hasPort) s else "$s:$PORT")
    }

    /// eigene IPv4 im WLAN/LAN (für die Suche im /24)
    fun ownIPv4(ctx: Context): Inet4Address? {
        val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val lp = cm.getLinkProperties(cm.activeNetwork ?: return null) ?: return null
        return lp.linkAddresses.map { it.address }.filterIsInstance<Inet4Address>().firstOrNull { !it.isLoopbackAddress }
    }

    /// Suche im eigenen /24 nach Unforget-Servern auf Port 8080 (höchstens ca. 10 s)
    fun scan(ctx: Context): List<JSONObject> {
        val me = ownIPv4(ctx) ?: return emptyList()
        val p = me.address
        val prefix = "${p[0].toInt() and 255}.${p[1].toInt() and 255}.${p[2].toInt() and 255}."
        val pool = Executors.newFixedThreadPool(32)
        val found = java.util.Collections.synchronizedList(mutableListOf<JSONObject>())
        for (i in 1..254) {
            pool.execute {
                val base = "http://$prefix$i:$PORT"
                info(base, 600)?.let { found.add(JSONObject().put("base", base).put("host", "$prefix$i").put("version", it.optString("version"))) }
            }
        }
        pool.shutdown()
        pool.awaitTermination(15, TimeUnit.SECONDS)
        pool.shutdownNow()
        return found.sortedBy { it.getString("host").substringAfterLast('.').toIntOrNull() ?: 0 }
    }

    private val cf: CertificateFactory by lazy { CertificateFactory.getInstance("X.509") }

    /// CA aus PEM oder DER
    fun parseCert(b: ByteArray): X509Certificate? = try {
        cf.generateCertificate(ByteArrayInputStream(b)) as X509Certificate
    } catch (_: Exception) {
        null
    }

    /// SHA-256 wie am Server angezeigt (Einstellungen → Sichere Verbindung): AA:BB:…
    fun fingerprint(c: X509Certificate): String =
        MessageDigest.getInstance("SHA-256").digest(c.encoded).joinToString(":") { "%02X".format(it) }

    /// Zertifikat der Seite: von der gemerkten CA unterschrieben und gültig?
    fun trusted(err: SslError, ca: X509Certificate): Boolean = try {
        val leaf: X509Certificate? = if (Build.VERSION.SDK_INT >= 29) {
            err.certificate.x509Certificate
        } else {
            SslCertificate.saveState(err.certificate).getByteArray("x509-certificate")?.let { parseCert(it) }
        }
        if (leaf == null) false else {
            leaf.checkValidity()
            leaf.verify(ca.publicKey)
            true
        }
    } catch (_: Exception) {
        false
    }
}
