package vn.castmanhinh.dienthoai

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.bluetooth.BluetoothManager
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.projection.MediaProjectionManager
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.net.Inet4Address
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.nio.ByteBuffer
import java.util.UUID
import java.util.concurrent.CopyOnWriteArrayList

/** Cùng mã với app máy tính. */
private val SERVICE: UUID = UUID.fromString("6f1d3c52-8a47-4e0b-9c1e-2b7d5a90e314")
private const val CHANNEL = "ket-noi"
private const val NOTE = 1
private const val PORT = 8730
/** Không nối được máy tính trong chừng này thì thôi, để khỏi tốn pin. */
private const val GIVE_UP_MS = 5 * 60_000L

enum class Phase { IDLE, SEARCHING, WAITING, CONNECTED }

/** Giữ kết nối với một máy tính và chạy tiếp khi app bị thu nhỏ. */
class LinkService : Service() {
    companion object {
        private const val CONNECT = "noi"
        private const val DISCONNECT = "ngat"
        private const val CAST = "chieu"
        private const val STOP_CAST = "dung-chieu"
        private const val SEND = "gui"

        @Volatile var running: LinkService? = null
            private set
        /** Câu báo lỗi gần nhất, hiện trên màn hình chính. */
        @Volatile var message = ""
        var onChange: (() -> Unit)? = null
        private val main = Handler(Looper.getMainLooper())
        private val notify = Runnable { onChange?.invoke() }

        fun changed() {
            if (!main.hasCallbacks(notify)) main.postDelayed(notify, 100)
        }

        private fun intent(c: Context, action: String) = Intent(c, LinkService::class.java).setAction(action)
        fun connect(c: Context, address: String) = c.startForegroundService(intent(c, CONNECT).putExtra("may", address))
        fun disconnect(c: Context) = c.startService(intent(c, DISCONNECT))
        fun cast(c: Context, code: Int, data: Intent) = c.startForegroundService(intent(c, CAST).putExtra("ma", code).putExtra("quyen", data))
        fun stopCast(c: Context) = c.startService(intent(c, STOP_CAST))
        fun send(c: Context, uris: List<Uri>) = c.startForegroundService(intent(c, SEND).apply {
            // Quyền đọc tệp đi theo clipData và còn hiệu lực chừng nào dịch vụ còn chạy.
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            clipData = android.content.ClipData.newRawUri("", uris.first()).apply { uris.drop(1).forEach { addItem(android.content.ClipData.Item(it)) } }
        })
    }

    private val store by lazy { Store(this) }
    private val links = CopyOnWriteArrayList<Link>()
    val files by lazy { Files(this, store, ::best, ::changed) }
    @Volatile var pc: Pc? = null
        private set
    @Volatile private var waiting = false
    /** Tăng lên mỗi lần đổi máy hoặc ngắt, để các luồng của lượt cũ tự dừng. */
    @Volatile private var turn = 0
    private var server: ServerSocket? = null
    private var caster: Caster? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var screenLock: PowerManager.WakeLock? = null
    private var lastAlive = 0L

    val casting get() = caster != null
    val phase get() = when {
        links.any { it.alive } -> Phase.CONNECTED
        waiting -> Phase.WAITING
        pc != null -> Phase.SEARCHING
        else -> Phase.IDLE
    }
    val wifi get() = best()?.wifi == true

    /** Có Wi-Fi thì dùng Wi-Fi. */
    fun best(): Link? = links.filter { it.alive }.run { find { it.wifi } ?: firstOrNull() }

    override fun onBind(i: Intent?) = null

    override fun onCreate() {
        super.onCreate()
        running = this
        getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel(CHANNEL, "Kết nối máy tính", NotificationManager.IMPORTANCE_LOW))
        getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(network)
        main.postDelayed(::watch, 5000)
    }

    override fun onDestroy() {
        endCast()
        close()
        files.close()
        main.removeCallbacksAndMessages(null)
        getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(network)
        running = null
        changed()
        super.onDestroy()
    }

    override fun onStartCommand(i: Intent?, flags: Int, id: Int): Int {
        when (i?.action) {
            CONNECT -> {
                val address = i.getStringExtra("may").orEmpty()
                foreground()
                store.pcs.find { it.address == address }?.let(::open) ?: stopSelf()
            }
            SEND -> {
                foreground()
                val clip = i.clipData
                val uris = (0 until (clip?.itemCount ?: 0)).mapNotNull { clip!!.getItemAt(it).uri }
                if (pc == null) store.pcs.firstOrNull { it.key.isNotEmpty() }?.let(::open)
                if (pc == null) {
                    message = "Hãy kết nối với máy tính trước khi gửi tệp."
                    stopSelf()
                } else files.send(uris)
            }
            CAST -> beginCast(i)
            STOP_CAST -> endCast()
            DISCONNECT -> stopSelf()
            else -> stopSelf()
        }
        changed()
        return START_NOT_STICKY
    }

    // ---- Thông báo ----

    private fun foreground(withScreen: Boolean = casting) {
        val type = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE or
            (if (withScreen) ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION else 0)
        startForeground(NOTE, note(), type)
    }

    private fun note(): Notification {
        fun action(name: String) = PendingIntent.getService(this, name.hashCode(), intent(this, name), PendingIntent.FLAG_IMMUTABLE)
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val name = pc?.name.orEmpty()
        val text = when {
            casting -> "Đang chiếu màn hình lên $name"
            phase == Phase.CONNECTED -> "Đã nối với $name"
            else -> "Đang nối với $name"
        }
        return Notification.Builder(this, CHANNEL).setSmallIcon(R.drawable.ic_note).setContentTitle(text).setContentIntent(open).setOngoing(true)
            .apply { if (casting) addAction(Notification.Action.Builder(null, "Dừng chiếu", action(STOP_CAST)).build()) }
            .addAction(Notification.Action.Builder(null, "Ngắt kết nối", action(DISCONNECT)).build())
            .build()
    }

    private fun refresh() {
        if (pc != null) getSystemService(NotificationManager::class.java).notify(NOTE, note())
        changed()
    }

    // ---- Kết nối ----

    private fun open(to: Pc) {
        if (pc?.address == to.address) return
        endCast()
        close()
        message = ""
        pc = to
        lastAlive = System.currentTimeMillis()
        val mine = ++turn
        val s = (PORT until PORT + 10).firstNotNullOfOrNull { p ->
            runCatching { ServerSocket().apply { reuseAddress = true; bind(InetSocketAddress(p)) } }.getOrNull()
        }
        server = s
        if (s != null) Thread({ listen(s, mine) }, "wifi").start()
        Thread({ bluetooth(to.address, mine) }, "bluetooth").start()
        refresh()
    }

    private fun close() {
        turn++
        pc = null
        waiting = false
        runCatching { server?.close() }
        server = null
        links.forEach { it.close() }
        links.clear()
    }

    /** Dừng hẳn, kèm lý do để người dùng biết. */
    private fun quit(why: String) {
        message = why
        main.post { stopSelf() }
    }

    private fun addresses() = NetworkInterface.getNetworkInterfaces().toList()
        // Bỏ mạng di động và VPN: máy tính không gọi tới được.
        .filter { n -> n.isUp && !n.isLoopback && listOf("rmnet", "ccmni", "pdp", "tun", "ppp", "v4-", "clat").none { n.name.startsWith(it) } }
        .flatMap { it.inetAddresses.toList() }.filterIsInstance<Inet4Address>().filter { it.isSiteLocalAddress }.map { it.hostAddress!! }
        .let { if (BuildConfig.DEBUG) it + "127.0.0.1" else it } // máy ảo khi chạy thử

    private fun hello(type: String) = JSONObject().put("t", type).put("id", store.phoneId)
        .put("name", Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME) ?: Build.MODEL)
        .put("ips", JSONArray(runCatching { addresses() }.getOrDefault(emptyList()))).put("port", server?.localPort ?: 0).toString()

    private val network = object : ConnectivityManager.NetworkCallback() {
        override fun onLinkPropertiesChanged(n: Network, p: LinkProperties) {
            Thread { val text = hello("net"); links.forEach { it.json(text) } }.start()
        }
    }

    /** Socket Bluetooth. Bản thử trên máy ảo dùng địa chỉ dạng tcp:máy:cổng. */
    @SuppressLint("MissingPermission") // MainActivity chỉ cho bấm nối khi đã có quyền.
    private fun dial(address: String): Pipe {
        if (BuildConfig.DEBUG && address.startsWith("tcp:")) {
            val (host, port) = address.removePrefix("tcp:").split(":")
            val s = Socket(host, port.toInt())
            return Pipe(s.getInputStream(), s.getOutputStream(), s::close)
        }
        val adapter = getSystemService(BluetoothManager::class.java).adapter
        if (adapter?.isEnabled != true) throw IOException("Bluetooth đang tắt")
        val s = adapter.getRemoteDevice(address).createRfcommSocketToServiceRecord(SERVICE)
        try { s.connect() } catch (e: IOException) { runCatching { s.close() }; throw e }
        return Pipe(s.inputStream.buffered(16 shl 10), s.outputStream, s::close)
    }

    private fun bluetooth(address: String, mine: Int) {
        var pause = 2000L
        while (turn == mine) {
            try {
                val pipe = dial(address)
                try {
                    pipe.writer.to.write(MAGIC)
                    pipe.writer.send(byteArrayOf(JSON.toByte()) + hello("hello").toByteArray())
                    waiting = true // máy đã quen thì trả lời ngay
                    refresh()
                    val answer = JSONObject(pipe.reader.next().drop(1).toByteArray().decodeToString())
                    waiting = false
                    if (turn != mine) return pipe.close()
                    if (answer.optString("t") != "welcome") {
                        pipe.close()
                        return quit("Máy tính chưa cho phép kết nối.")
                    }
                    val known = Pc(address, answer.getString("name"), answer.getString("id"), answer.getString("key"))
                    pc = known
                    store.remember(known)
                    pause = 2000
                    message = ""
                    run(Link(false, pipe), pipe, mine)
                } finally {
                    waiting = false
                    pipe.close()
                }
            } catch (e: Exception) {
                if (turn != mine) return
                if (best() == null) message = when {
                    e.message == "Bluetooth đang tắt" -> "Bluetooth đang tắt. Hãy bật Bluetooth."
                    else -> "Chưa thấy app trên máy tính. Hãy mở app ở máy tính và kiểm tra Bluetooth của nó. Đang thử lại."
                }
                refresh()
            }
            Thread.sleep(pause)
            pause = minOf(pause * 2, 30_000)
        }
    }

    private fun listen(s: ServerSocket, mine: Int) {
        while (turn == mine) {
            val c = runCatching { s.accept() }.getOrNull() ?: return
            Thread({
                try {
                    c.soTimeout = 5000
                    c.tcpNoDelay = true
                    val pipe = Pipe(c.getInputStream().buffered(64 shl 10), c.getOutputStream(), c::close)
                    pipe.secure { id -> pc?.takeIf { it.id == id && turn == mine }?.key?.unhex()?.takeIf { it.size == 32 } }
                    pipe.writer.send(byteArrayOf(JSON.toByte()) + hello("hello").toByteArray())
                    pipe.reader.next() // giải mã được nghĩa là đúng máy tính
                    c.soTimeout = 0
                    if (turn == mine) run(Link(true, pipe), pipe, mine)
                } catch (_: Exception) {
                } finally {
                    runCatching { c.close() }
                }
            }, "wifi-khach").start()
        }
    }

    /** Đọc cho tới khi mất kết nối. */
    private fun run(link: Link, pipe: Pipe, mine: Int) {
        links.filter { it.wifi == link.wifi }.forEach { it.close() }
        links.add(link)
        if (turn != mine) link.close()
        message = ""
        linksChanged()
        try {
            while (true) {
                val p = pipe.reader.next()
                link.heard()
                when (p[0].toInt()) {
                    JSON -> command(link, JSONObject(String(p, 1, p.size - 1)))
                    FILE -> files.data(p)
                    SEEN -> if (p.size == 9) caster?.seen(ByteBuffer.wrap(p).getLong(1))
                }
            }
        } catch (_: Exception) {
        } finally {
            link.close()
            links.remove(link)
            files.lost(link)
            ControlService.running?.release()
            lastAlive = System.currentTimeMillis()
            if (turn == mine) linksChanged()
        }
    }

    private fun linksChanged() {
        caster?.linkChanged()
        main.post { refresh() }
    }

    private fun command(link: Link, v: JSONObject) {
        val id = v.optInt("id")
        when (v.optString("t")) {
            "ping" -> link.json("""{"t":"pong"}""")
            "stop" -> main.post { endCast() }
            "forget" -> {
                pc?.let { store.pcs = store.pcs.map { p -> if (p.address == it.address) p.copy(id = "", key = "") else p } }
                quit("Máy tính đã xóa điện thoại này khỏi danh sách.")
            }
            // Chỉ nghe lệnh khi đang chiếu, lúc người dùng biết máy tính đang thấy màn hình.
            "input" -> caster?.let { c -> v.optJSONArray("e")?.let { ControlService.running?.input(it, c.screen()) } }
            "offer" -> files.offer(link, id, v.optString("name"), v.optLong("size"))
            "end" -> files.end(id)
            "drop" -> files.drop(id)
            "got" -> files.answered(id, v.optBoolean("ok"))
            "cancel" -> files.answered(id, false)
        }
    }

    /** Năm giây một lần: dò kết nối chết, và thôi tìm nếu đã quá lâu. */
    private fun watch() {
        links.forEach { if (it.silentMs > 16_000) it.close() else it.json("""{"t":"ping"}""") }
        if (links.any { it.alive } || waiting) lastAlive = System.currentTimeMillis()
        else if (pc != null && System.currentTimeMillis() - lastAlive > GIVE_UP_MS) quit("Đã ngừng tìm máy tính. Bấm vào máy tính để nối lại.")
        main.postDelayed(::watch, 5000)
    }

    /** Quyền điều khiển vừa bật hoặc tắt trong phần Trợ năng. */
    fun controlChanged() {
        if (casting) best()?.json("""{"t":"control","on":${ControlService.running != null}}""")
    }

    // ---- Chiếu ----

    private fun beginCast(i: Intent) {
        endCast()
        foreground(withScreen = true)
        @Suppress("DEPRECATION") val permit = i.getParcelableExtra<Intent>("quyen")
        val projection = permit?.let { getSystemService(MediaProjectionManager::class.java).getMediaProjection(i.getIntExtra("ma", 0), it) }
        if (projection == null || best() == null) {
            projection?.stop()
            message = "Chưa nối được với máy tính nên chưa chiếu được."
            return if (pc == null) stopSelf() else foreground()
        }
        val sound = store.sound && checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) == android.content.pm.PackageManager.PERMISSION_GRANTED
        val c = Caster(this, projection, store.quality, sound, ::best) { main.post { endCast() } }
        caster = c
        c.start()
        wifiLock = getSystemService(WifiManager::class.java)
            .createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "cast").apply { runCatching { acquire() } }
        // Màn hình tắt thì hình cũng tắt, mà lúc điều khiển từ máy tính không ai chạm vào điện thoại.
        @Suppress("DEPRECATION")
        screenLock = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.SCREEN_DIM_WAKE_LOCK, "dienthoai:cast").apply { acquire(4 * 3600_000L) }
        refresh()
    }

    private fun endCast() {
        val c = caster ?: return
        caster = null
        c.stop()
        runCatching { wifiLock?.release() }
        wifiLock = null
        runCatching { screenLock?.release() }
        screenLock = null
        ControlService.running?.release()
        best()?.json("""{"t":"uncast"}""")
        if (pc != null) runCatching { foreground() }
        refresh()
    }
}
