package pt.pombo.correio

import android.Manifest
import android.content.ContentResolver
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.enableEdgeToEdge
import androidx.core.content.IntentCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // Before super.onCreate (which starts Rust), so the file is already there
    // when the interface mounts and asks for it.
    saveShare(intent)

    // The name the person recognizes is the one in Settings ("Device name",
    // e.g. "Living room tablet"), only reachable from Android code. It is
    // written to a file BEFORE super.onCreate (which starts Rust), so Rust can
    // read it when creating/updating the identity.
    // The files had Portuguese names until S7b: the old ones go.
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

    // Android stops showing the dialog after two refusals.
    if (noMediaLocation()) {
      requestPermissions(arrayOf(Manifest.permission.ACCESS_MEDIA_LOCATION), 1)
    }

    // Starts the foreground service that keeps the app receiving in the
    // background (without it, some vendors' Android blocks incoming
    // connections) and holds the mDNS MulticastLock. It stops on its own when
    // the app is swiped away (stopWithTask).
    val service = Intent(this, ReceiverService::class.java)
    startForegroundService(service)
  }

  override fun onResume() {
    super.onResume()
    noteLocation()
  }

  override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
    super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    noteLocation()
  }

  private fun noMediaLocation(): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
      checkSelfPermission(Manifest.permission.ACCESS_MEDIA_LOCATION) != PackageManager.PERMISSION_GRANTED

  /**
   * Records in a file whether Android will strip the location from the photos
   * and videos the app reads, so Rust can warn before sending them. Without
   * the permission, the file arrives with the same size and different
   * content, and none of our checks notices.
   */
  private fun noteLocation() {
    try {
      val marker = java.io.File(applicationInfo.dataDir, "no-media-location")
      if (noMediaLocation()) marker.writeText("") else marker.delete()
    } catch (_: Throwable) {
    }
  }

  // The app is `singleTask`: when already open, a share does not repeat
  // onCreate, it arrives here. It runs before onResume, so the file is written
  // by the time the WebView reappears and asks.
  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    saveShare(intent)
  }

  /**
   * Only accepts what another app hands over through `content://`. A
   * `file://`, or this app's own provider, would open with this app's
   * permissions: whoever shares could ask in this way for the identity itself
   * to be sent.
   */
  private fun fromOtherApp(uri: Uri): Boolean =
    uri.scheme == ContentResolver.SCHEME_CONTENT &&
      uri.authority?.substringAfterLast('@') != "$packageName.fileprovider"

  /**
   * Writes to a file the URIs another app shared here, one per line.
   *
   * The file **always** describes the current intent: an intent that is not a
   * share deletes it. The read permission on a shared `content://` lasts only
   * while this activity lives and cannot be persisted; a URI left over from a
   * share never consumed would be used in a session where it is no longer
   * valid, and fail with a permission error nobody would understand.
   */
  private fun saveShare(intent: Intent?) {
    val uris: List<Uri> = when (intent?.action) {
      Intent.ACTION_SEND ->
        listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
      Intent.ACTION_SEND_MULTIPLE ->
        IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
          ?: emptyList()
      // Includes plain-text sharing, which brings no EXTRA_STREAM: there is no
      // file to send.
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
