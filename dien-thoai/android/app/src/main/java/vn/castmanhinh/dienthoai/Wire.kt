package vn.castmanhinh.dienthoai

import java.io.DataInputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/*
 * Đường nối với máy tính, khớp với link.rs bên app máy tính.
 * Mỗi gói: độ dài 4 byte, rồi loại 1 byte và dữ liệu. Qua Wi-Fi thì phần sau độ dài được mã hóa AES-256-GCM.
 */

val MAGIC = "CMH1".toByteArray()
const val JSON = 1
const val VIDEO = 2
const val AUDIO = 3
const val FILE = 4
const val SEEN = 5
private const val MAX_PACKET = 8 shl 20
private const val MAX_BULK = 2

fun random(n: Int) = ByteArray(n).also { SecureRandom().nextBytes(it) }
fun ByteArray.hex() = joinToString("") { "%02x".format(it) }
fun String.unhex(): ByteArray? =
    if (length % 2 != 0) null else runCatching { chunked(2).map { it.toInt(16).toByte() }.toByteArray() }.getOrNull()

/** Một chiều mã hóa. Số đếm tăng theo gói nên gói bị phát lại hay đảo chỗ sẽ không giải được. */
class Seal(key: ByteArray, way: String, pc: ByteArray, phone: ByteArray) {
    private val aes = Mac.getInstance("HmacSHA256").run {
        init(SecretKeySpec(key, "HmacSHA256"))
        update(way.toByteArray())
        update(pc)
        SecretKeySpec(doFinal(phone), "AES")
    }
    private var count = 0L

    private fun run(mode: Int, body: ByteArray, sealedSize: Int): ByteArray {
        val nonce = ByteBuffer.allocate(12).putInt(0).putLong(count++).array()
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(mode, aes, GCMParameterSpec(128, nonce))
        c.updateAAD(ByteBuffer.allocate(4).putInt(sealedSize).array())
        return c.doFinal(body)
    }

    fun seal(body: ByteArray) = run(Cipher.ENCRYPT_MODE, body, body.size + 16)
    fun open(body: ByteArray) = run(Cipher.DECRYPT_MODE, body, body.size)
}

class PacketReader(input: InputStream) {
    val from = DataInputStream(input)
    var seal: Seal? = null

    /** Gói kế tiếp, loại ở byte đầu. */
    fun next(): ByteArray {
        val n = from.readInt()
        if (n !in 1..MAX_PACKET) throw IOException("gói quá lớn")
        val body = ByteArray(n).also { from.readFully(it) }
        val plain = try { seal?.open(body) ?: body } catch (e: java.security.GeneralSecurityException) { throw IOException("sai khóa", e) }
        if (plain.isEmpty()) throw IOException("gói rỗng")
        return plain
    }
}

class PacketWriter(val to: OutputStream) {
    var seal: Seal? = null

    fun send(body: ByteArray) {
        val out = seal?.seal(body) ?: body
        to.write(ByteBuffer.allocate(4 + out.size).putInt(out.size).put(out).array())
        to.flush()
    }
}

/** Hai nửa của một kết nối, cùng cách đóng nó từ luồng khác. */
class Pipe(input: InputStream, output: OutputStream, val close: () -> Unit) {
    val reader = PacketReader(input)
    val writer = PacketWriter(output)

    /** Máy tính gọi tới qua Wi-Fi. `keyOf` trả về khóa ứng với mã máy tính, hoặc null nếu là máy lạ. */
    fun secure(keyOf: (String) -> ByteArray?) {
        val head = ByteArray(36).also { reader.from.readFully(it) }
        if (!head.copyOf(4).contentEquals(MAGIC)) throw IOException("không phải app máy tính")
        val key = keyOf(head.copyOfRange(4, 20).hex()) ?: throw IOException("máy lạ")
        val theirs = head.copyOfRange(20, 36)
        val mine = random(16)
        writer.to.write(mine)
        writer.to.flush()
        reader.seal = Seal(key, "pc", theirs, mine)
        writer.seal = Seal(key, "phone", theirs, mine)
    }
}

/** Đầu gửi của một kết nối đang sống. Thứ tự ưu tiên: lệnh, hình và tiếng, rồi mới tới tệp. */
class Link(val wifi: Boolean, private val pipe: Pipe) {
    private val lock = Object()
    private val urgent = ArrayDeque<ByteArray>()
    private val media = ArrayDeque<ByteArray>()
    private val bulk = ArrayDeque<ByteArray>()
    private var dead = false
    @Volatile var heardAt = now()
    val alive get() = synchronized(lock) { !dead }
    val mediaWaiting get() = synchronized(lock) { media.size }
    /** Cỡ mỗi miếng tệp: qua Bluetooth thì nhỏ, để hình chen vào được. */
    val chunk get() = if (wifi) 64 shl 10 else 8 shl 10

    init {
        Thread({
            try {
                while (true) pipe.writer.send(take() ?: break)
            } catch (_: IOException) {
            }
            close()
        }, "gui").start()
    }

    private fun now() = System.nanoTime() / 1_000_000
    val silentMs get() = now() - heardAt
    fun heard() { heardAt = now() }

    private fun take(): ByteArray? = synchronized(lock) {
        while (true) {
            if (dead) return null
            urgent.removeFirstOrNull()?.let { return it }
            media.removeFirstOrNull()?.let { return it }
            bulk.removeFirstOrNull()?.let { lock.notifyAll(); return it }
            lock.wait()
        }
        @Suppress("UNREACHABLE_CODE") null
    }

    fun json(text: String) = put(urgent, byteArrayOf(JSON.toByte()) + text.toByteArray())
    fun media(packet: ByteArray) = put(media, packet)
    private fun put(q: ArrayDeque<ByteArray>, p: ByteArray) = synchronized(lock) { q.addLast(p); lock.notifyAll() }

    /** Xếp một gói tệp, chờ nếu đường truyền chưa kịp. false nghĩa là đã mất kết nối. */
    fun bulk(packet: ByteArray): Boolean = synchronized(lock) {
        while (!dead && bulk.size >= MAX_BULK) lock.wait()
        if (!dead) { bulk.addLast(packet); lock.notifyAll() }
        !dead
    }

    fun close() {
        synchronized(lock) {
            if (dead) return
            dead = true
            lock.notifyAll()
        }
        runCatching { pipe.close() }
    }
}
