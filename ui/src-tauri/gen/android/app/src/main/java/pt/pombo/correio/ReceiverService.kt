package pt.pombo.correio

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder

class ReceiverService : Service() {
    private val notices by lazy { Notices(this) }
    private val copies by lazy { Copies(applicationContext) }
    private var multicast: WifiManager.MulticastLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        try {
            val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            multicast = wifi.createMulticastLock("pombo-mdns").apply {
                setReferenceCounted(false)
                acquire()
            }
        } catch (_: Throwable) {
        }
        (getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager).registerDefaultNetworkCallback(network)
        notices.start()
        copies.start()
    }

    private val network = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
            noteMobileData(!capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED))
        }

        override fun onLost(network: Network) = noteMobileData(false)
    }

    private fun noteMobileData(on: Boolean) {
        try {
            val marker = java.io.File(applicationInfo.dataDir, "on-mobile-data")
            if (on) marker.writeText("") else marker.delete()
        } catch (_: Throwable) {
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val channel = "pombo_reception"
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.deleteNotificationChannel("pombo_rececao")
        val spoken = spoken()
        nm.createNotificationChannel(
            NotificationChannel(channel, spoken.getString(R.string.reception), NotificationManager.IMPORTANCE_LOW)
        )

        val notification: Notification = Notification.Builder(this, channel)
            .setContentTitle("Pombo-Correio")
            .setContentText(spoken.getString(R.string.ready))
            .setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setOngoing(true)
            .build()

        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(1, notification)
        }

        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        if (!java.io.File(applicationInfo.dataDir, "keep-receiving").exists()) stopSelf()
    }

    override fun onDestroy() {
        notices.stop()
        copies.stop()
        (getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager).unregisterNetworkCallback(network)
        multicast?.let { if (it.isHeld) it.release() }
        multicast = null
        super.onDestroy()
    }
}
