package vn.castmanhinh.dienthoai

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Environment
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

/** Một tệp đang chuyển. `got` là câu trả lời của máy tính: đã lưu xong hay không. */
class Transfer(val id: Int, val incoming: Boolean, val name: String, @Volatile var size: Long) {
    @Volatile var done = 0L
    @Volatile var stop = false
    @Volatile var got: Boolean? = null
}

/** Gửi và nhận tệp. Tệp nhận về nằm trong Download/Từ máy tính. */
class Files(private val context: Context, private val store: Store, private val link: () -> Link?, private val changed: () -> Unit) {
    private class Receiving(val link: Link, val transfer: Transfer, val uri: Uri, val out: OutputStream, val mime: String)

    private val receiving = ConcurrentHashMap<Int, Receiving>()
    private val next = AtomicInteger(1)
    private val sender = Executors.newSingleThreadExecutor()
    val transfers = java.util.concurrent.CopyOnWriteArrayList<Transfer>()
    private val resolver get() = context.contentResolver

    private fun finish(t: Transfer, ok: Boolean, uri: Uri? = null, mime: String? = null) {
        transfers.remove(t)
        synchronized(store) {
            store.history = listOf(Entry(System.currentTimeMillis(), t.incoming, t.name, t.size, ok, uri?.toString(), mime)) + store.history
        }
        changed()
    }

    // ---- Nhận ----

    fun offer(from: Link, id: Int, rawName: String, size: Long) {
        val name = rawName.substringAfterLast('/').substringAfterLast('\\').filter { !it.isISOControl() }.trim().take(150).ifEmpty { "tệp" }
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase()) ?: "application/octet-stream"
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, name)
            put(MediaStore.MediaColumns.MIME_TYPE, mime)
            put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/Từ máy tính")
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val opened = runCatching {
            val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)!!
            uri to resolver.openOutputStream(uri)!!
        }.getOrNull() ?: return from.json("""{"t":"cancel","id":$id}""")
        val t = Transfer(id, true, name, size)
        transfers.add(t)
        receiving[id] = Receiving(from, t, opened.first, opened.second, mime)
        changed()
    }

    fun data(packet: ByteArray) {
        if (packet.size <= 5) return
        val id = ByteBuffer.wrap(packet).getInt(1)
        val r = receiving[id] ?: return
        val t = r.transfer
        val n = packet.size - 5
        val ok = !t.stop && t.done + n <= t.size && runCatching { r.out.write(packet, 5, n) }.isSuccess
        if (ok) {
            t.done += n
            changed()
        } else {
            r.link.json("""{"t":"cancel","id":$id}""")
            drop(id)
        }
    }

    fun end(id: Int) {
        val r = receiving.remove(id) ?: return
        val ok = r.transfer.done == r.transfer.size && runCatching {
            r.out.close()
            resolver.update(r.uri, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null) == 1
        }.getOrDefault(false)
        if (!ok) discard(r)
        r.link.json("""{"t":"got","id":$id,"ok":$ok}""")
        finish(r.transfer, ok, if (ok) r.uri else null, r.mime)
    }

    fun drop(id: Int) {
        val r = receiving.remove(id) ?: return
        discard(r)
        finish(r.transfer, false)
    }

    private fun discard(r: Receiving) {
        runCatching { r.out.close() }
        runCatching { resolver.delete(r.uri, null, null) }
    }

    fun lost(dead: Link) = receiving.filterValues { it.link === dead }.keys.forEach(::drop)

    // ---- Gửi ----

    fun answered(id: Int, ok: Boolean) = transfers.filter { !it.incoming && it.id == id }.forEach { it.got = ok }

    fun send(uris: List<Uri>) = uris.forEach { uri ->
        val (name, size) = describe(uri)
        val t = Transfer(next.getAndIncrement(), false, name, maxOf(size, 0))
        transfers.add(t)
        changed()
        sender.execute { finish(t, !t.stop && runCatching { sendOne(uri, t, size) }.getOrDefault(false)) }
    }

    fun cancel(t: Transfer) { t.stop = true }

    fun close() {
        transfers.forEach { it.stop = true }
        sender.shutdown()
    }

    private fun describe(uri: Uri): Pair<String, Long> {
        var name: String? = null
        var size = -1L
        runCatching {
            resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use {
                if (it.moveToFirst()) {
                    name = it.getString(0)
                    if (!it.isNull(1)) size = it.getLong(1)
                }
            }
        }
        return (name ?: uri.lastPathSegment?.substringAfterLast('/') ?: "tệp") to size
    }

    private fun sendOne(uri: Uri, t: Transfer, known: Long): Boolean {
        val until = System.currentTimeMillis() + 60_000
        while (link() == null) {
            if (t.stop || System.currentTimeMillis() > until) return false
            Thread.sleep(300)
        }
        val input = resolver.openInputStream(uri) ?: return false
        if (known > 0) return input.use { pour(it, t) }
        // Nguồn không cho biết cỡ (hoặc báo 0): chép ra tệp tạm để biết trước cỡ.
        val temp = File.createTempFile("gui", null, context.cacheDir)
        try {
            input.use { i -> temp.outputStream().use { i.copyTo(it) } }
            t.size = temp.length()
            return temp.inputStream().use { pour(it, t) }
        } finally {
            temp.delete()
        }
    }

    private fun pour(input: InputStream, t: Transfer): Boolean {
        val to = link() ?: return false
        to.json(JSONObject().put("t", "offer").put("id", t.id).put("name", t.name).put("size", t.size).toString())
        val head = ByteBuffer.allocate(5).put(FILE.toByte()).putInt(t.id).array()
        val buffer = ByteArray(to.chunk)
        while (t.done < t.size) {
            val n = input.read(buffer, 0, minOf(buffer.size.toLong(), t.size - t.done).toInt())
            if (n <= 0 || t.stop || t.got != null || !to.bulk(head + buffer.copyOf(n))) {
                to.bulk(byteArrayOf(JSON.toByte()) + """{"t":"drop","id":${t.id}}""".toByteArray())
                return false
            }
            t.done += n
            changed()
        }
        if (!to.bulk(byteArrayOf(JSON.toByte()) + """{"t":"end","id":${t.id}}""".toByteArray())) return false
        val until = System.currentTimeMillis() + 60_000
        while (t.got == null && to.alive && System.currentTimeMillis() < until) Thread.sleep(50)
        return t.got == true
    }
}
