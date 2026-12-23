package pt.pombo.correio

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
            if (notice.optBoolean("over")) manager.cancel(tag, 1)
            else if (!MainActivity.onScreen) post(tag, notice)
        }
    }

    private fun post(tag: String, notice: JSONObject) {
        manager.createNotificationChannel(
            NotificationChannel("pombo_files", notice.getString("channel"), NotificationManager.IMPORTANCE_HIGH)
        )
        val open = PendingIntent.getActivity(
            context, 0, Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        manager.notify(tag, 1, Notification.Builder(context, "pombo_files")
            .setContentTitle(notice.getString("title"))
            .setContentText(notice.getString("body"))
            .setStyle(Notification.BigTextStyle().bigText(notice.getString("body")))
            .setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setContentIntent(open)
            .setAutoCancel(true)
            .build())
    }
}
