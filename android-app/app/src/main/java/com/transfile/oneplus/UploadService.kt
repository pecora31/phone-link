package com.transfile.oneplus

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

class UploadService : Service() {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private lateinit var nm: NotificationManager

    override fun onCreate() {
        super.onCreate()
        nm = getSystemService(NotificationManager::class.java)
        ensureChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val target = intent?.getStringExtra(EXTRA_TARGET) ?: "folder"
        val text = intent?.getStringExtra(EXTRA_TEXT)
        val uris: ArrayList<Uri>? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent?.getParcelableArrayListExtra(EXTRA_URIS, Uri::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent?.getParcelableArrayListExtra(EXTRA_URIS)
        }

        val notifId = NOTIF_PROGRESS_BASE + (startId % 100)
        startForeground(
            notifId,
            buildProgressNotif("Đang kết nối máy Windows...", 0, true)
        )

        scope.launch {
            val outcome = when {
                !text.isNullOrBlank() -> TransFileClient.sendText(applicationContext, text, target)
                !uris.isNullOrEmpty() -> {
                    var lastUpdate = 0L
                    TransFileClient.uploadUris(applicationContext, uris, target) { sent, total ->
                        val now = System.currentTimeMillis()
                        if (now - lastUpdate > 250) {
                            lastUpdate = now
                            val pct = if (total > 0) ((sent * 100) / total).toInt().coerceIn(0, 100) else 0
                            val msg = if (total > 0) {
                                "Đang gửi ${uris.size} tệp ($pct%)"
                            } else {
                                "Đang gửi ${uris.size} tệp (${sent / 1024} KB)"
                            }
                            nm.notify(notifId, buildProgressNotif(msg, pct, total <= 0))
                        }
                    }
                }
                else -> UploadOutcome(false, "Không có dữ liệu để gửi")
            }

            showResultNotification(startId, outcome)
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf(startId)
        }

        return START_NOT_STICKY
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val ch = NotificationChannel(
                CHANNEL_ID,
                "Truyền tệp TransFile",
                NotificationManager.IMPORTANCE_LOW
            )
            val resultCh = NotificationChannel(
                RESULT_CHANNEL_ID,
                "Kết quả TransFile",
                NotificationManager.IMPORTANCE_DEFAULT
            )
            nm.createNotificationChannel(ch)
            nm.createNotificationChannel(resultCh)
        }
    }

    private fun buildProgressNotif(text: String, progress: Int, indeterminate: Boolean): Notification {
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_app_icon)
            .setContentTitle("TransFile")
            .setContentText(text)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setProgress(100, progress, indeterminate)
            .build()
    }

    private fun showResultNotification(startId: Int, outcome: UploadOutcome) {
        val title = if (outcome.ok) "TransFile — Hoàn tất" else "TransFile — Thất bại"
        val notif = NotificationCompat.Builder(this, RESULT_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_app_icon)
            .setContentTitle(title)
            .setContentText(outcome.message)
            .setAutoCancel(true)
            .build()
        nm.notify(NOTIF_RESULT_BASE + (startId % 100), notif)
    }

    companion object {
        const val EXTRA_TARGET = "target"
        const val EXTRA_URIS = "uris"
        const val EXTRA_TEXT = "text"
        private const val CHANNEL_ID = "transfile_upload"
        private const val RESULT_CHANNEL_ID = "transfile_result"
        private const val NOTIF_PROGRESS_BASE = 2000
        private const val NOTIF_RESULT_BASE = 3000
    }
}
