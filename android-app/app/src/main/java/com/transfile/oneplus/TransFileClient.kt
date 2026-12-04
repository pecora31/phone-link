package com.transfile.oneplus

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.MultipartBody
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okio.BufferedSink
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.util.concurrent.TimeUnit

data class DiscoveredHost(
    val ip: String,
    val hostname: String,
    val port: Int
)

data class UploadOutcome(
    val ok: Boolean,
    val message: String
)

data class OutboxItem(
    val id: String,
    val name: String,
    val size: Long,
    val isText: Boolean,
    val text: String?
)

object TransFileClient {
    private val pingClient = OkHttpClient.Builder()
        .connectTimeout(1500, TimeUnit.MILLISECONDS)
        .readTimeout(2000, TimeUnit.MILLISECONDS)
        .build()

    private val uploadClient = OkHttpClient.Builder()
        .connectTimeout(10, TimeUnit.SECONDS)
        .writeTimeout(0, TimeUnit.SECONDS)
        .readTimeout(120, TimeUnit.SECONDS)
        .build()

    fun discoverOnLan(): List<DiscoveredHost> {
        val found = linkedMapOf<String, DiscoveredHost>()
        val probe = "TRANSFILE_DISCOVER_V1".toByteArray(Charsets.UTF_8)
        var socket: DatagramSocket? = null
        try {
            socket = DatagramSocket()
            socket.broadcast = true
            socket.soTimeout = 1100

            val packet = DatagramPacket(
                probe,
                probe.size,
                InetAddress.getByName("255.255.255.255"),
                8788
            )
            socket.send(packet)

            val buf = ByteArray(512)
            val deadline = System.currentTimeMillis() + 1200
            while (System.currentTimeMillis() < deadline) {
                try {
                    val resp = DatagramPacket(buf, buf.size)
                    socket.receive(resp)
                    val text = String(resp.data, 0, resp.length, Charsets.UTF_8)
                    val json = JSONObject(text)
                    if (json.optString("service") == "transfile") {
                        val ip = resp.address.hostAddress ?: continue
                        val hostname = json.optString("hostname", ip)
                        val port = json.optInt("port", 8787)
                        found[ip] = DiscoveredHost(ip, hostname, port)
                    }
                } catch (_: Exception) {
                    break
                }
            }
        } catch (_: Exception) {
        } finally {
            socket?.close()
        }
        return found.values.toList()
    }

    fun pingBaseUrl(host: String, port: Int): String? {
        val url = "http://$host:$port/api/ping"
        val req = Request.Builder().url(url).get().build()
        return try {
            pingClient.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return null
                val body = resp.body?.string().orEmpty()
                val json = JSONObject(body)
                if (json.optString("service") == "transfile") {
                    json.optString("hostname", host)
                } else null
            }
        } catch (_: Exception) {
            null
        }
    }

    fun resolveReachableHost(ctx: Context): String? {
        val port = Prefs.getPort(ctx)
        for (host in Prefs.getHosts(ctx)) {
            if (pingBaseUrl(host, port) != null) {
                Prefs.setActiveHost(ctx, host)
                return host
            }
        }
        return null
    }

    fun sendText(ctx: Context, text: String, target: String): UploadOutcome {
        val host = resolveReachableHost(ctx)
            ?: return UploadOutcome(false, "PC unreachable")
        val port = Prefs.getPort(ctx)
        val token = Prefs.getToken(ctx)

        val payload = JSONObject()
            .put("text", text)
            .put("target", target)
            .toString()

        val req = Request.Builder()
            .url("http://$host:$port/api/text")
            .header("X-Auth-Token", token)
            .post(payload.toRequestBody("application/json; charset=utf-8".toMediaType()))
            .build()

        return try {
            uploadClient.newCall(req).execute().use { resp ->
                val body = resp.body?.string().orEmpty()
                val json = runCatching { JSONObject(body) }.getOrNull()
                if (resp.isSuccessful && json?.optBoolean("ok") == true) {
                    UploadOutcome(true, json.optString("message", "Sent"))
                } else {
                    val err = json?.optString("error").orEmpty().ifBlank { "HTTP ${resp.code}" }
                    UploadOutcome(false, err)
                }
            }
        } catch (e: Exception) {
            UploadOutcome(false, e.localizedMessage ?: "Network error")
        }
    }

    fun uploadUris(
        ctx: Context,
        uris: List<Uri>,
        target: String,
        onProgress: (sentBytes: Long, totalBytes: Long) -> Unit
    ): UploadOutcome {
        val host = resolveReachableHost(ctx)
            ?: return UploadOutcome(false, "PC unreachable")
        val port = Prefs.getPort(ctx)
        val token = Prefs.getToken(ctx)
        val imageMode = if (Prefs.isImageAsBitmap(ctx)) "bitmap" else "file"

        var totalBytes = 0L
        val entries = uris.map { uri ->
            val meta = queryUriMeta(ctx, uri)
            if (meta.size > 0) totalBytes += meta.size
            meta
        }

        val multipart = MultipartBody.Builder().setType(MultipartBody.FORM)
        var sentSoFar = 0L

        for (entry in entries) {
            val mime = entry.mimeType ?: "application/octet-stream"
            val body = StreamingUriRequestBody(
                ctx = ctx,
                uri = entry.uri,
                contentType = mime,
                knownLength = entry.size
            ) { delta ->
                sentSoFar += delta
                onProgress(sentSoFar, totalBytes)
            }
            multipart.addFormDataPart("file", entry.displayName, body)
        }

        val url = "http://$host:$port/api/upload?target=$target&image_mode=$imageMode"
        val req = Request.Builder()
            .url(url)
            .header("X-Auth-Token", token)
            .post(multipart.build())
            .build()

        return try {
            uploadClient.newCall(req).execute().use { resp ->
                val body = resp.body?.string().orEmpty()
                val json = runCatching { JSONObject(body) }.getOrNull()
                if (resp.isSuccessful && json?.optBoolean("ok") == true) {
                    UploadOutcome(true, json.optString("message", "Sent"))
                } else {
                    val err = json?.optString("error").orEmpty().ifBlank { "HTTP ${resp.code}" }
                    UploadOutcome(false, err)
                }
            }
        } catch (e: Exception) {
            UploadOutcome(false, e.localizedMessage ?: "Transfer failed")
        }
    }

    fun fetchOutbox(ctx: Context): List<OutboxItem> {
        val host = resolveReachableHost(ctx) ?: return emptyList()
        val port = Prefs.getPort(ctx)
        val token = Prefs.getToken(ctx)
        val req = Request.Builder()
            .url("http://$host:$port/api/outbox")
            .header("X-Auth-Token", token)
            .get()
            .build()

        return try {
            pingClient.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return emptyList()
                val arr = JSONArray(resp.body?.string().orEmpty())
                val out = mutableListOf<OutboxItem>()
                for (i in 0 until arr.length()) {
                    val o = arr.getJSONObject(i)
                    out.add(
                        OutboxItem(
                            id = o.getString("id"),
                            name = o.optString("name", "file"),
                            size = o.optLong("size", 0L),
                            isText = o.optBoolean("is_text", false),
                            text = if (o.isNull("text")) null else o.optString("text")
                        )
                    )
                }
                out
            }
        } catch (_: Exception) {
            emptyList()
        }
    }

    fun downloadOutboxItem(
        ctx: Context,
        item: OutboxItem,
        onProgress: (downloaded: Long, total: Long) -> Unit
    ): Boolean {
        val host = resolveReachableHost(ctx) ?: return false
        val port = Prefs.getPort(ctx)
        val token = Prefs.getToken(ctx)

        val req = Request.Builder()
            .url("http://$host:$port/api/outbox/${item.id}")
            .header("X-Auth-Token", token)
            .get()
            .build()

        val saved = try {
            uploadClient.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return false
                val body = resp.body ?: return false
                val total = body.contentLength().let { if (it > 0) it else item.size }
                val ext = item.name.substringAfterLast('.', "").lowercase()
                val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
                    ?: when (ext) {
                        "jpg", "jpeg", "png", "webp", "gif", "heic", "heif", "avif", "bmp" -> "image/*"
                        "mp4", "mov", "mkv", "webm", "avi", "3gp", "m4v" -> "video/*"
                        else -> "application/octet-stream"
                    }

                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    val (collection, relPath) = when {
                        mime.startsWith("image/") ->
                            MediaStore.Images.Media.EXTERNAL_CONTENT_URI to "${Environment.DIRECTORY_PICTURES}/TransFile"
                        mime.startsWith("video/") ->
                            MediaStore.Video.Media.EXTERNAL_CONTENT_URI to "${Environment.DIRECTORY_MOVIES}/TransFile"
                        else ->
                            MediaStore.Downloads.EXTERNAL_CONTENT_URI to "${Environment.DIRECTORY_DOWNLOADS}/TransFile"
                    }
                    val values = ContentValues().apply {
                        put(MediaStore.MediaColumns.DISPLAY_NAME, item.name)
                        put(MediaStore.MediaColumns.MIME_TYPE, mime)
                        put(MediaStore.MediaColumns.RELATIVE_PATH, relPath)
                        put(MediaStore.MediaColumns.IS_PENDING, 1)
                    }
                    val resolver = ctx.contentResolver
                    val uri = resolver.insert(collection, values) ?: return false
                    try {
                        resolver.openOutputStream(uri)?.use { out ->
                            body.byteStream().use { input ->
                                val buf = ByteArray(64 * 1024)
                                var copied = 0L
                                while (true) {
                                    val n = input.read(buf)
                                    if (n == -1) break
                                    out.write(buf, 0, n)
                                    copied += n
                                    onProgress(copied, total)
                                }
                            }
                        } ?: return false
                        values.clear()
                        values.put(MediaStore.MediaColumns.IS_PENDING, 0)
                        resolver.update(uri, values, null, null)
                        true
                    } catch (_: Exception) {
                        resolver.delete(uri, null, null)
                        false
                    }
                } else {
                    @Suppress("DEPRECATION")
                    val dir = File(
                        Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                        "TransFile"
                    ).apply { mkdirs() }
                    val outFile = File(dir, item.name)
                    FileOutputStream(outFile).use { out ->
                        body.byteStream().use { input ->
                            val buf = ByteArray(64 * 1024)
                            var copied = 0L
                            while (true) {
                                val n = input.read(buf)
                                if (n == -1) break
                                out.write(buf, 0, n)
                                copied += n
                                onProgress(copied, total)
                            }
                        }
                    }
                    true
                }
            }
        } catch (_: Exception) {
            false
        }

        if (saved) {
            val delReq = Request.Builder()
                .url("http://$host:$port/api/outbox/${item.id}")
                .header("X-Auth-Token", token)
                .delete()
                .build()
            runCatching { pingClient.newCall(delReq).execute().close() }
        }
        return saved
    }

    private data class UriMeta(
        val uri: Uri,
        val displayName: String,
        val size: Long,
        val mimeType: String?
    )

    private fun queryUriMeta(ctx: Context, uri: Uri): UriMeta {
        var name = "file_${System.currentTimeMillis()}"
        var size = -1L
        val mime = ctx.contentResolver.getType(uri)

        ctx.contentResolver.query(uri, null, null, null, null)?.use { cursor ->
            val nameIdx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            val sizeIdx = cursor.getColumnIndex(OpenableColumns.SIZE)
            if (cursor.moveToFirst()) {
                if (nameIdx >= 0) {
                    cursor.getString(nameIdx)?.let { if (it.isNotBlank()) name = it }
                }
                if (sizeIdx >= 0 && !cursor.isNull(sizeIdx)) {
                    size = cursor.getLong(sizeIdx)
                }
            }
        }

        return UriMeta(uri, name, size, mime)
    }

    private class StreamingUriRequestBody(
        private val ctx: Context,
        private val uri: Uri,
        private val contentType: String,
        private val knownLength: Long,
        private val onChunkWritten: (Long) -> Unit
    ) : RequestBody() {

        override fun contentType() = contentType.toMediaTypeOrNull()

        override fun contentLength(): Long = if (knownLength >= 0) knownLength else -1L

        override fun writeTo(sink: BufferedSink) {
            val input = ctx.contentResolver.openInputStream(uri)
                ?: throw IOException("Cannot open URI: $uri")
            input.use { stream ->
                val buffer = ByteArray(64 * 1024)
                while (true) {
                    val read = stream.read(buffer)
                    if (read == -1) break
                    sink.write(buffer, 0, read)
                    onChunkWritten(read.toLong())
                }
            }
        }
    }
}
