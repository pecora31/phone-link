package com.transfile.oneplus

import android.content.Context
import org.json.JSONObject

data class PairConfig(
    val name: String,
    val hosts: List<String>,
    val port: Int,
    val token: String
)

object Prefs {
    private const val PREF_NAME = "transfile_prefs"
    private const val KEY_HOSTS = "hosts"
    private const val KEY_ACTIVE_HOST = "active_host"
    private const val KEY_PORT = "port"
    private const val KEY_TOKEN = "token"
    private const val KEY_PC_NAME = "pc_name"
    private const val KEY_IMAGE_BITMAP = "image_as_bitmap"

    private fun sp(ctx: Context) = ctx.getSharedPreferences(PREF_NAME, Context.MODE_PRIVATE)

    fun savePair(ctx: Context, cfg: PairConfig) {
        val hostsJoined = cfg.hosts.distinct().filter { it.isNotBlank() }.joinToString(",")
        val primary = cfg.hosts.firstOrNull().orEmpty()
        sp(ctx).edit()
            .putString(KEY_PC_NAME, cfg.name)
            .putString(KEY_HOSTS, hostsJoined)
            .putString(KEY_ACTIVE_HOST, primary)
            .putInt(KEY_PORT, cfg.port)
            .putString(KEY_TOKEN, cfg.token)
            .apply()
    }

    fun saveManual(ctx: Context, host: String, port: Int, token: String) {
        val existing = getHosts(ctx).toMutableList()
        val cleanHost = host.trim()
        if (cleanHost.isNotEmpty() && !existing.contains(cleanHost)) {
            existing.add(0, cleanHost)
        }
        sp(ctx).edit()
            .putString(KEY_ACTIVE_HOST, cleanHost)
            .putString(KEY_HOSTS, existing.joinToString(","))
            .putInt(KEY_PORT, port)
            .putString(KEY_TOKEN, token.trim())
            .apply()
    }

    fun setActiveHost(ctx: Context, host: String) {
        sp(ctx).edit().putString(KEY_ACTIVE_HOST, host.trim()).apply()
    }

    fun getActiveHost(ctx: Context): String = sp(ctx).getString(KEY_ACTIVE_HOST, "") ?: ""

    fun getHosts(ctx: Context): List<String> {
        val raw = sp(ctx).getString(KEY_HOSTS, "") ?: ""
        val list = raw.split(",").map { it.trim() }.filter { it.isNotEmpty() }.toMutableList()
        val active = getActiveHost(ctx)
        if (active.isNotEmpty()) {
            list.remove(active)
            list.add(0, active)
        }
        return list.distinct()
    }

    fun getPort(ctx: Context): Int = sp(ctx).getInt(KEY_PORT, 8787)

    fun getToken(ctx: Context): String = sp(ctx).getString(KEY_TOKEN, "") ?: ""

    fun getPcName(ctx: Context): String = sp(ctx).getString(KEY_PC_NAME, "Windows PC") ?: "Windows PC"

    fun isImageAsBitmap(ctx: Context): Boolean = sp(ctx).getBoolean(KEY_IMAGE_BITMAP, true)

    fun setImageAsBitmap(ctx: Context, enabled: Boolean) {
        sp(ctx).edit().putBoolean(KEY_IMAGE_BITMAP, enabled).apply()
    }

    fun isConfigured(ctx: Context): Boolean =
        getHosts(ctx).isNotEmpty() && getToken(ctx).isNotBlank()

    fun parseQrPayload(raw: String): PairConfig? {
        return try {
            val obj = JSONObject(raw.trim())
            val token = obj.getString("token")
            val port = obj.optInt("port", 8787)
            val name = obj.optString("name", "Windows PC")
            val hostsArr = obj.optJSONArray("hosts")
            val hosts = mutableListOf<String>()
            if (hostsArr != null) {
                for (i in 0 until hostsArr.length()) {
                    val h = hostsArr.optString(i)
                    if (h.isNotBlank()) hosts.add(h)
                }
            }
            if (token.isBlank() || hosts.isEmpty()) null
            else PairConfig(name = name, hosts = hosts, port = port, token = token)
        } catch (_: Exception) {
            null
        }
    }
}
