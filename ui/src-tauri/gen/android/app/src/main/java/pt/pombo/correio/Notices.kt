package pt.pombo.correio

import android.content.res.Configuration
import java.util.Locale
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.FileObserver
import org.json.JSONObject
import java.io.File

class Notices(private val context: Context) {
    private val folder = File(context.applicationInfo.dataDir, "notices").apply { mkdirs() }
    private val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
    private val observer = object : FileObserver(folder.path, CREATE or MOVED_TO or CLOSE_WRITE) {
        override fun onEvent(event: Int, path: String?) = show()
    }

    fun start() {
        folder.listFiles()?.forEach { it.delete() }
        observer.startWatching()
    }

    fun stop() = observer.stopWatching()

    @Synchronized
    private fun show() {
        for (file in folder.listFiles { f -> f.name.endsWith(".json") } ?: return) {
            val notice = try { JSONObject(file.readText()) } catch (_: Throwable) { continue }
            file.delete()
            val tag = file.name.removeSuffix(".json")
            if (notice.optString("kind") == "over") manager.cancel(tag, 1)
            else if (!MainActivity.onScreen) post(tag, notice)
        }
    }

    private fun post(tag: String, notice: JSONObject) {
        val spoken = context.spoken()
        manager.createNotificationChannel(
            NotificationChannel("pombo_files", spoken.getString(R.string.files), NotificationManager.IMPORTANCE_HIGH)
        )
        val family = notice.getString("kind") == "family"
        val title = when (notice.getString("kind")) {
            "arrived" -> spoken.getString(R.string.arrived)
            "family" -> spoken.getString(R.string.may_lead, notice.getString("from"))
            else -> spoken.getString(R.string.wants_to_send, notice.getString("from"))
        }
        val text = if (family) spoken.getString(R.string.may_lead_text) else notice.getString("file")
        val open = PendingIntent.getActivity(
            context, 0, Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        manager.notify(tag, 1, Notification.Builder(context, "pombo_files")
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setSmallIcon(if (family) android.R.drawable.stat_notify_error else android.R.drawable.stat_sys_download_done)
            .setContentIntent(open)
            .setAutoCancel(true)
            .build())
    }
}

fun Context.spoken(): Context {
    val chosen = try { File(applicationInfo.dataDir, "language").readText().trim() } catch (_: Throwable) { return this }
    val configuration = Configuration(resources.configuration).apply { setLocale(Locale.forLanguageTag(chosen)) }
    return createConfigurationContext(configuration)
}
