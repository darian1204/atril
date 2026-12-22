package mx.atril.partituras

import android.app.Service
import android.content.Intent
import android.os.Binder
import android.os.IBinder
import android.util.Log
import com.chaquo.python.Python
import com.chaquo.python.android.AndroidPlatform
import java.io.File
import kotlin.concurrent.thread

/** Corre el lector de partituras en Python. `reader.rs` le habla por `lector.sock`. */
class LectorService : Service() {
  private val binder = Binder()

  override fun onCreate() {
    super.onCreate()
    thread(name = "atril-lector") {
      try {
        System.loadLibrary("onnxruntime")
        if (!Python.isStarted()) Python.start(AndroidPlatform(this))
        Python.getInstance().getModule("servicio").callAttr("serve", File(filesDir, "lector.sock").path)
      } catch (e: Throwable) {
        // Se cierra el proceso para que Android lo levante limpio.
        Log.e("Atril", "El lector se detuvo", e)
        android.os.Process.killProcess(android.os.Process.myPid())
      }
    }
  }

  override fun onBind(intent: Intent): IBinder = binder
}
