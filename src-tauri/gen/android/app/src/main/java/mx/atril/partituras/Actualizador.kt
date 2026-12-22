package mx.atril.partituras

import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Log
import android.webkit.JavascriptInterface
import android.webkit.WebView
import java.net.HttpURLConnection
import java.net.URL
import kotlin.concurrent.thread
import org.json.JSONObject

/**
 * Actualizaciones en la tablet: el actualizador de Tauri no funciona en Android.
 *
 * La interfaz llama a `check` e `install` y recibe la respuesta en `window.atrilUpdate`.
 * Android solo acepta el APK si está firmado con la misma llave que la app instalada.
 */
class Actualizador(private val activity: Activity, private val webView: WebView) {
  private val action = "${activity.packageName}.INSTALADA"
  @Volatile private var busy = false

  private val result = object : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
      when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
        PackageInstaller.STATUS_PENDING_USER_ACTION -> {
          @Suppress("DEPRECATION")
          val confirm = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT)
          if (confirm != null) activity.startActivity(confirm)
        }
        PackageInstaller.STATUS_SUCCESS -> busy = false
        PackageInstaller.STATUS_FAILURE_ABORTED -> fail("Se canceló la instalación")
        PackageInstaller.STATUS_FAILURE_STORAGE -> fail("No hay espacio en la tablet")
        PackageInstaller.STATUS_FAILURE_CONFLICT, PackageInstaller.STATUS_FAILURE_INVALID ->
          fail("La actualización no es válida para esta copia de Atril")
        else -> fail("La tablet no dejó instalar la actualización")
      }
    }
  }

  init {
    val filter = IntentFilter(action)
    if (Build.VERSION.SDK_INT >= 33) activity.registerReceiver(result, filter, Context.RECEIVER_NOT_EXPORTED)
    else @Suppress("UnspecifiedRegisterReceiverFlag") activity.registerReceiver(result, filter)
  }

  fun close() = activity.unregisterReceiver(result)

  @JavascriptInterface
  fun check() {
    thread {
      try {
        val latest = latest()
        val found = if (newer(latest.getString("version"), BuildConfig.VERSION_NAME)) latest else null
        tell("found", found?.let { JSONObject().put("version", it.getString("version")).put("notes", it.optString("notes")) })
      } catch (e: Exception) {
        Log.w("Atril", "Buscar actualización", e)
        tell("offline", "No pude buscar actualizaciones. Revisa la conexión a internet.")
      }
    }
  }

  @JavascriptInterface
  fun install() {
    if (busy) return
    if (!activity.packageManager.canRequestPackageInstalls()) {
      val settings = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}"))
      activity.runOnUiThread { activity.startActivity(settings) }
      tell("error", "Dale permiso a Atril para instalar y vuelve a tocar Actualizar")
      return
    }
    busy = true
    thread {
      val installer = activity.packageManager.packageInstaller
      var id = -1
      try {
        val apk = latest().getJSONObject("platforms").getJSONObject("android-aarch64").getString("url")
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setAppPackageName(activity.packageName)
        if (Build.VERSION.SDK_INT >= 31) {
          params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        }
        id = installer.createSession(params)
        installer.openSession(id).use { session ->
          download(apk, session)
          val flags = PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
          val done = PendingIntent.getBroadcast(activity, id, Intent(action).setPackage(activity.packageName), flags)
          session.commit(done.intentSender)
        }
      } catch (e: Exception) {
        Log.w("Atril", "Actualizar", e)
        if (id >= 0) try { installer.abandonSession(id) } catch (_: Exception) {}
        fail("La descarga se interrumpió. Vuelve a intentarlo.")
      }
    }
  }

  private fun download(url: String, session: PackageInstaller.Session) {
    val connection = open(url)
    try {
      val total = connection.contentLengthLong
      connection.inputStream.use { from ->
        session.openWrite("atril.apk", 0, total).use { to ->
          val buffer = ByteArray(1 shl 16)
          var received = 0L
          var told = -1L
          while (true) {
            val count = from.read(buffer)
            if (count < 0) break
            to.write(buffer, 0, count)
            received += count
            val percent = if (total > 0) received * 100 / total else 0
            if (percent != told) {
              told = percent
              tell("progress", percent)
            }
          }
          check(total < 0 || received == total) { "llegaron $received de $total bytes" }
          session.fsync(to)
        }
      }
    } finally {
      connection.disconnect()
    }
  }

  private fun latest(): JSONObject {
    val connection = open(LATEST)
    try {
      return JSONObject(connection.inputStream.bufferedReader().readText())
    } finally {
      connection.disconnect()
    }
  }

  private fun open(url: String): HttpURLConnection {
    require(url.startsWith("https://")) { "solo https" }
    val connection = URL(url).openConnection() as HttpURLConnection
    connection.connectTimeout = 15_000
    connection.readTimeout = 30_000
    connection.useCaches = false
    check(connection.responseCode == 200) { "respuesta ${connection.responseCode}" }
    return connection
  }

  private fun fail(message: String) {
    busy = false
    tell("error", message)
  }

  private fun tell(kind: String, value: Any?) {
    val text = JSONObject().put("kind", kind).put("value", value ?: JSONObject.NULL).toString()
    webView.post { webView.evaluateJavascript("window.atrilUpdate?.($text)", null) }
  }

  companion object {
    const val LATEST = "https://github.com/darian1204/atril/releases/latest/download/latest.json"

    fun newer(offered: String, installed: String): Boolean {
      val parts = { v: String -> v.removePrefix("v").split('.', '-').map { it.toIntOrNull() ?: 0 } }
      val (a, b) = parts(offered) to parts(installed)
      for (i in 0 until maxOf(a.size, b.size)) {
        val (x, y) = a.getOrElse(i) { 0 } to b.getOrElse(i) { 0 }
        if (x != y) return x > y
      }
      return false
    }
  }
}
