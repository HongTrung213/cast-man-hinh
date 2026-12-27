package vn.castmanhinh.dienthoai

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

/** Một máy tính đã biết. `id` và `key` có sau lần đầu được máy tính cho phép. */
data class Pc(val address: String, val name: String, val id: String = "", val key: String = "")

/** Một dòng lịch sử tệp. `uri` chỉ có với tệp nhận về. */
data class Entry(val at: Long, val incoming: Boolean, val name: String, val size: Long, val ok: Boolean, val uri: String?, val mime: String?)

/** Mức hình khi đi qua Wi-Fi. `side` là cạnh ngắn, điểm ảnh. */
enum class Quality(val label: String, val side: Int, val fps: Int, val bitrate: Int) {
    LIGHT("Nhẹ", 720, 30, 3_000_000),
    SHARP("Nét", 1080, 30, 7_000_000),
    SMOOTH("Mượt", 1080, 60, 12_000_000),
}

class Store(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences("app", Context.MODE_PRIVATE)

    val phoneId: String = prefs.getString("id", null) ?: random(16).hex().also { prefs.edit().putString("id", it).apply() }

    private fun list(key: String): List<JSONObject> {
        val a = runCatching { JSONArray(prefs.getString(key, "[]")) }.getOrDefault(JSONArray())
        return (0 until a.length()).map { a.getJSONObject(it) }
    }

    /** Máy dùng gần nhất ở đầu. */
    var pcs: List<Pc>
        get() = list("pcs").map { Pc(it.getString("address"), it.getString("name"), it.optString("id"), it.optString("key")) }
        set(v) = prefs.edit().putString("pcs", JSONArray(v.map {
            JSONObject().put("address", it.address).put("name", it.name).put("id", it.id).put("key", it.key)
        }).toString()).apply()

    fun remember(pc: Pc) { pcs = listOf(pc) + pcs.filter { it.address != pc.address } }
    fun forget(address: String) { pcs = pcs.filter { it.address != address } }

    var history: List<Entry>
        get() = list("history").map {
            Entry(it.getLong("at"), it.getBoolean("in"), it.getString("name"), it.getLong("size"), it.getBoolean("ok"),
                it.optString("uri").ifEmpty { null }, it.optString("mime").ifEmpty { null })
        }
        set(v) = prefs.edit().putString("history", JSONArray(v.take(200).map {
            JSONObject().put("at", it.at).put("in", it.incoming).put("name", it.name).put("size", it.size).put("ok", it.ok)
                .put("uri", it.uri ?: "").put("mime", it.mime ?: "")
        }).toString()).apply()

    var quality: Quality
        get() = Quality.entries.getOrElse(prefs.getInt("quality", 0)) { Quality.LIGHT }
        set(v) = prefs.edit().putInt("quality", v.ordinal).apply()

    var sound: Boolean
        get() = prefs.getBoolean("sound", false)
        set(v) = prefs.edit().putBoolean("sound", v).apply()
}
