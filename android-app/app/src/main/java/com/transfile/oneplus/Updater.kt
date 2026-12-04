package com.transfile.oneplus

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.TimeUnit

sealed class UpdateCheckResult {
    data class UpToDate(val currentVersion: String) : UpdateCheckResult()
    data class Available(val tag: String, val apkUrl: String) : UpdateCheckResult()
    data class OpenBrowser(val url: String) : UpdateCheckResult()
    data class Error(val message: String) : UpdateCheckResult()
}

object Updater {
    private const val RELEASES_API = "https://api.github.com/repos/pecora31/phone-link/releases/latest"
    private const val RELEASES_PAGE = "https://github.com/pecora31/phone-link/releases"
    private const val APK_ASSET = "TransFile-OnePlus.apk"

    private val client = OkHttpClient.Builder()
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .build()

    fun checkLatest(): UpdateCheckResult {
        val req = Request.Builder()
            .url(RELEASES_API)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "TransFile-Android")
            .get()
            .build()

        return try {
            client.newCall(req).execute().use { resp ->
                if (resp.code == 404 || resp.code == 401 || resp.code == 403) {
                    return UpdateCheckResult.OpenBrowser(RELEASES_PAGE)
                }
                if (!resp.isSuccessful) {
                    return UpdateCheckResult.Error("HTTP ${resp.code}")
                }
                val json = JSONObject(resp.body?.string().orEmpty())
                val tag = json.optString("tag_name")
                val htmlUrl = json.optString("html_url", RELEASES_PAGE)
                val current = BuildConfig.VERSION_NAME

                if (!isNewer(tag, current)) {
                    return UpdateCheckResult.UpToDate("v$current")
                }

                val assets = json.optJSONArray("assets")
                var apkUrl: String? = null
                if (assets != null) {
                    for (i in 0 until assets.length()) {
                        val a = assets.getJSONObject(i)
                        if (a.optString("name") == APK_ASSET) {
                            apkUrl = a.optString("browser_download_url")
                            break
                        }
                    }
                }

                if (apkUrl.isNullOrBlank()) {
                    UpdateCheckResult.OpenBrowser(htmlUrl)
                } else {
                    UpdateCheckResult.Available(tag, apkUrl)
                }
            }
        } catch (e: Exception) {
            UpdateCheckResult.Error(e.localizedMessage ?: "Network error")
        }
    }

    fun downloadApk(
        ctx: Context,
        apkUrl: String,
        onProgress: (percent: Int) -> Unit
    ): File? {
        val req = Request.Builder()
            .url(apkUrl)
            .header("User-Agent", "TransFile-Android")
            .get()
            .build()

        return try {
            client.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return null
                val body = resp.body ?: return null
                val total = body.contentLength()

                val dir = File(ctx.cacheDir, "updates").apply { mkdirs() }
                val outFile = File(dir, APK_ASSET)
                body.byteStream().use { input ->
                    FileOutputStream(outFile).use { output ->
                        val buf = ByteArray(32 * 1024)
                        var copied = 0L
                        var lastPct = -1
                        while (true) {
                            val n = input.read(buf)
                            if (n == -1) break
                            output.write(buf, 0, n)
                            copied += n
                            if (total > 0) {
                                val pct = ((copied * 100) / total).toInt().coerceIn(0, 100)
                                if (pct != lastPct) {
                                    lastPct = pct
                                    onProgress(pct)
                                }
                            }
                        }
                    }
                }
                outFile
            }
        } catch (_: Exception) {
            null
        }
    }

    fun installApk(ctx: Context, apkFile: File) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !ctx.packageManager.canRequestPackageInstalls()) {
            val permIntent = Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:${ctx.packageName}")
            ).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            ctx.startActivity(permIntent)
            return
        }

        val uri = FileProvider.getUriForFile(ctx, "${ctx.packageName}.fileprovider", apkFile)
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        ctx.startActivity(intent)
    }

    private fun parseSemver(raw: String): Triple<Long, Long, Long>? {
        val clean = raw.trim().trimStart('v', 'V').substringBefore('-').substringBefore('+')
        val parts = clean.split('.')
        val maj = parts.getOrNull(0)?.toLongOrNull() ?: return null
        val min = parts.getOrNull(1)?.toLongOrNull() ?: 0L
        val pat = parts.getOrNull(2)?.toLongOrNull() ?: 0L
        return Triple(maj, min, pat)
    }

    private fun isNewer(remoteTag: String, currentVersion: String): Boolean {
        val r = parseSemver(remoteTag) ?: return false
        val c = parseSemver(currentVersion) ?: return false
        if (r.first != c.first) return r.first > c.first
        if (r.second != c.second) return r.second > c.second
        return r.third > c.third
    }
}
