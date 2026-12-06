package pt.pombo.correio

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder

/**
 * Foreground service that keeps the app receiving in the background.
 *
 * Without it, some vendors' Android drops incoming connections as soon as the
 * app leaves the foreground (the SYN arrives and is filtered), and receiving
 * with the screen off does not work. It hosts no work: the reception server
 * runs in the app process (started in Rust's `setup`); this service only keeps
 * the process alive and with network priority, and holds the MulticastLock for
 * mDNS.
 *
 * `START_NOT_STICKY` on purpose: if the OS kills the service, it does not
 * restart it in a process with no activity, which would have no Rust server.
 * A foreground service is rarely killed; if it is, the person reopens the app.
 */
class ReceiverService : Service() {
    private var multicast: WifiManager.MulticastLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        // MulticastLock: without it Android filters multicast packets and mDNS
        // neither sees nor is seen on the local network. Piece B of the plan,
        // here because this is where there is Android context and the right
        // lifecycle.
        try {
            val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            multicast = wifi.createMulticastLock("pombo-mdns").apply {
                setReferenceCounted(false)
                acquire()
            }
        } catch (_: Throwable) {
            // Without multicast, discovery falls back to direct IP; not fatal.
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val channel = "pombo_reception"
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        // The channel's id was Portuguese until S7b; the old one would stay in
        // the settings, empty.
        nm.deleteNotificationChannel("pombo_rececao")
        if (nm.getNotificationChannel(channel) == null) {
            nm.createNotificationChannel(
                NotificationChannel(channel, "Receção", NotificationManager.IMPORTANCE_LOW)
            )
        }

        val notification: Notification = Notification.Builder(this, channel)
            .setContentTitle("Pombo-Correio")
            .setContentText("Pronto a receber ficheiros")
            .setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setOngoing(true)
            .build()

        // The type must fit the one declared in the manifest (specialUse), or
        // the service crashes. Before API 34, without saying it, the
        // manifest's applies.
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(1, notification)
        }

        return START_NOT_STICKY
    }

    override fun onDestroy() {
        multicast?.let { if (it.isHeld) it.release() }
        multicast = null
        super.onDestroy()
    }
}
