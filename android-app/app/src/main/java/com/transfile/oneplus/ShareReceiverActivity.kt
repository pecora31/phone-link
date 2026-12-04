package com.transfile.oneplus

import android.content.ClipData
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat

class ShareReceiverActivity : AppCompatActivity() {

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        if (!Prefs.isConfigured(this)) {
            Toast.makeText(
                this,
                "Hãy quét mã QR trên máy Windows để ghép nối trước",
                Toast.LENGTH_LONG
            ).show()
            startActivity(Intent(this, MainActivity::class.java))
            finish()
            return
        }

        val componentName = intent?.component?.className.orEmpty()
        val target = if (componentName.endsWith("ShareToClipboardAlias")) {
            "clipboard"
        } else {
            "folder"
        }

        val uris = extractUris(intent)
        val sharedText = intent?.getStringExtra(Intent.EXTRA_TEXT)

        if (uris.isEmpty() && sharedText.isNullOrBlank()) {
            Toast.makeText(this, "Không đọc được nội dung chia sẻ", Toast.LENGTH_SHORT).show()
            finish()
            return
        }

        val svcIntent = Intent(this, UploadService::class.java).apply {
            putExtra(UploadService.EXTRA_TARGET, target)
            if (uris.isNotEmpty()) {
                putParcelableArrayListExtra(UploadService.EXTRA_URIS, uris)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                val clip = ClipData.newRawUri("transfile", uris[0])
                for (i in 1 until uris.size) {
                    clip.addItem(ClipData.Item(uris[i]))
                }
                clipData = clip
            } else {
                putExtra(UploadService.EXTRA_TEXT, sharedText)
            }
        }

        ContextCompat.startForegroundService(this, svcIntent)
        val label = if (target == "clipboard") "PC Clipboard" else "Phone files"
        Toast.makeText(this, "Đang gửi tới $label...", Toast.LENGTH_SHORT).show()
        finish()
    }

    private fun extractUris(intent: Intent?): ArrayList<Uri> {
        val result = ArrayList<Uri>()
        if (intent == null) return result

        when (intent.action) {
            Intent.ACTION_SEND -> {
                val uri: Uri? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableExtra(Intent.EXTRA_STREAM)
                }
                if (uri != null) result.add(uri)
            }
            Intent.ACTION_SEND_MULTIPLE -> {
                val list: ArrayList<Uri>? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)
                }
                if (list != null) result.addAll(list)
            }
        }
        return result
    }
}
