package com.skafuu.unforget

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

// 0.4 Abschnitt 5b: Passwoerter fuer Netzlaufwerke (SMB). Der Schluessel liegt im Android-Keystore (verlaesst das
// Geraet nie, nicht exportierbar); gespeichert wird nur der damit verschluesselte Text (AES-GCM) in den
// SharedPreferences der App. Kein Klartext auf dem Speicher, nichts in der Datenbank, nichts im Abgleich.
object Secrets {
  private const val ALIAS = "unforget-netdrives"
  private const val PREFS = "unforget-secrets"

  private fun key(): SecretKey {
    val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
    val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
    gen.init(KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
      .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
      .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
      .setKeySize(256)
      .build())
    return gen.generateKey()
  }

  fun put(ctx: Context, id: String, value: String) {
    val c = Cipher.getInstance("AES/GCM/NoPadding")
    c.init(Cipher.ENCRYPT_MODE, key())
    val enc = c.doFinal(value.toByteArray(Charsets.UTF_8))
    val blob = Base64.encodeToString(c.iv, Base64.NO_WRAP) + ":" + Base64.encodeToString(enc, Base64.NO_WRAP)
    ctx.getSharedPreferences(PREFS, 0).edit().putString(id, blob).apply()
  }

  fun get(ctx: Context, id: String): String? {
    val blob = ctx.getSharedPreferences(PREFS, 0).getString(id, null) ?: return null
    val (iv, enc) = blob.split(":").let { Pair(Base64.decode(it[0], Base64.NO_WRAP), Base64.decode(it[1], Base64.NO_WRAP)) }
    val c = Cipher.getInstance("AES/GCM/NoPadding")
    c.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, iv))
    return String(c.doFinal(enc), Charsets.UTF_8)
  }

  fun remove(ctx: Context, id: String) {
    ctx.getSharedPreferences(PREFS, 0).edit().remove(id).apply()
  }
}
