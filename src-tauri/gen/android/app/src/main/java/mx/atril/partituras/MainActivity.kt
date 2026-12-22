package mx.atril.partituras

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Bundle
import android.os.IBinder
import android.view.WindowManager
import android.webkit.WebView
import java.io.File

class MainActivity : TauriActivity() {
  private val lector = object : ServiceConnection {
    override fun onServiceConnected(name: ComponentName, service: IBinder) {}
    override fun onServiceDisconnected(name: ComponentName) {}
  }

  private var actualizador: Actualizador? = null

  override fun onCreate(savedInstanceState: Bundle?) {
    unpackSounds()
    super.onCreate(savedInstanceState)
    // Se toca viendo la hoja, sin tocar la pantalla.
    window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
    bindService(Intent(this, LectorService::class.java), lector, Context.BIND_AUTO_CREATE)
  }

  override fun onWebViewCreate(webView: WebView) {
    actualizador = Actualizador(this, webView).also { webView.addJavascriptInterface(it, "AtrilTablet") }
  }

  override fun onDestroy() {
    actualizador?.close()
    unbindService(lector)
    super.onDestroy()
  }

  /** El sintetizador necesita un archivo de verdad. Se copia una vez por versión. */
  private fun unpackSounds() {
    val sounds = File(filesDir, "GeneralUser-GS.sf2")
    val mark = File(filesDir, "sonidos.version")
    val version = packageManager.getPackageInfo(packageName, 0).lastUpdateTime.toString()
    if (sounds.exists() && mark.exists() && mark.readText() == version) return
    val temporary = File(filesDir, "sonidos.tmp")
    assets.open(sounds.name).use { from -> temporary.outputStream().use { from.copyTo(it, 1 shl 20) } }
    temporary.renameTo(sounds)
    mark.writeText(version)
  }
}
