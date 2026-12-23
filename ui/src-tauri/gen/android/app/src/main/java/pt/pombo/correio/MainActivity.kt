package pt.pombo.correio

import android.Manifest
import android.content.ContentResolver
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.content.IntentCompat

class MainActivity : TauriActivity() {
  companion object {
    @Volatile var onScreen = false
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    saveShare(intent)

    for (old in listOf("nome-dispositivo", "sem-localizacao", "partilha-pendente")) {
      try { java.io.File(applicationInfo.dataDir, old).delete() } catch (_: Throwable) {}
    }
    try {
      val name = android.provider.Settings.Global.getString(contentResolver, "device_name")
      if (!name.isNullOrBlank()) {
        java.io.File(applicationInfo.dataDir, "device-name").writeText(name.trim())
      }
    } catch (_: Throwable) {
    }

    noteLocation()

    enableEdgeToEdge()
    super.onCreate(savedInstanceState)

    val wanted = listOfNotNull(
      Manifest.permission.ACCESS_MEDIA_LOCATION.takeIf { noMediaLocation() },
      Manifest.permission.POST_NOTIFICATIONS.takeIf { noNotifications() }
    )
    if (wanted.isNotEmpty()) requestPermissions(wanted.toTypedArray(), 1)

    val service = Intent(this, ReceiverService::class.java)
    startForegroundService(service)
  }

  override fun onResume() {
    super.onResume()
    onScreen = true
    noteLocation()
  }

  private var page: WebView? = null

  override fun onWebViewCreate(webView: WebView) {
    page = webView
  }

  override fun onDestroy() {
    super.onDestroy()
    page?.destroy()
    page = null
  }

  override fun onPause() {
    onScreen = false
    super.onPause()
  }

  override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
    super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    noteLocation()
  }

  private fun noMediaLocation(): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
      checkSelfPermission(Manifest.permission.ACCESS_MEDIA_LOCATION) != PackageManager.PERMISSION_GRANTED

  private fun noNotifications(): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
      checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED

  private fun noteLocation() {
    try {
      val marker = java.io.File(applicationInfo.dataDir, "no-media-location")
      if (noMediaLocation()) marker.writeText("") else marker.delete()
    } catch (_: Throwable) {
    }
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    saveShare(intent)
  }

  private fun fromOtherApp(uri: Uri): Boolean =
    uri.scheme == ContentResolver.SCHEME_CONTENT &&
      uri.authority?.substringAfterLast('@') != "$packageName.fileprovider"

  private fun saveShare(intent: Intent?) {
    val uris: List<Uri> = when (intent?.action) {
      Intent.ACTION_SEND ->
        listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
      Intent.ACTION_SEND_MULTIPLE ->
        IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
          ?: emptyList()
      else -> emptyList()
    }.filter(::fromOtherApp)

    try {
      val file = java.io.File(applicationInfo.dataDir, "pending-share")
      if (uris.isEmpty()) file.delete()
      else file.writeText(uris.joinToString("\n"))
    } catch (_: Throwable) {
    }
  }
}
