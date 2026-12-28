package vn.castmanhinh.dienthoai

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.AlertDialog
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothClass
import android.bluetooth.BluetoothManager
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.content.res.ColorStateList
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.text.format.DateUtils
import android.text.format.Formatter
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.Switch
import android.widget.TextView
import android.widget.Toast

private const val BACK = 0xFF101317.toInt()
private const val CARD = 0xFF181D23.toInt()
private const val PLAIN = 0xFF242B33.toInt()
private const val GREEN = 0xFF4CC38A.toInt()
private const val TEXT = 0xFFE8EBEF.toInt()
private const val DIM = 0xFF97A1AD.toInt()
private const val BAD = 0xFFF0888B.toInt()

private const val ASK_BLUETOOTH = 1
private const val ASK_SOUND = 2
private const val ASK_NOTE = 3
private const val PICK_FILES = 11
private const val PICK_SCREEN = 12

class MainActivity : Activity() {
    private lateinit var store: Store
    private lateinit var status: LinearLayout
    private lateinit var pcs: LinearLayout
    private lateinit var control: LinearLayout
    private lateinit var options: LinearLayout
    private lateinit var files: LinearLayout
    private val drawn = HashMap<View, String>()
    private var askedBluetooth = false
    private var askedNote = false
    private val density get() = resources.displayMetrics.density

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        store = Store(this)
        val page = column().apply { setPadding(dp(16), dp(8), dp(16), dp(8)) }
        page.addView(text("Điện thoại lên máy tính", 22f, bold = true), wide(top = 8, bottom = 12))
        status = column().apply { background = round(CARD, 12); setPadding(dp(16), dp(16), dp(16), dp(16)) }
        pcs = column()
        control = column()
        options = column()
        files = column()
        for (v in listOf(status, pcs, control, options, files)) page.addView(v, wide(bottom = 20))
        val scroll = ScrollView(this).apply { setBackgroundColor(BACK); clipToPadding = false; addView(page) }
        scroll.setOnApplyWindowInsetsListener { v, i ->
            val (l, t, r, b) = if (Build.VERSION.SDK_INT >= 30) i.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout()).run { listOf(left, top, right, bottom) }
            else @Suppress("DEPRECATION") listOf(i.systemWindowInsetLeft, i.systemWindowInsetTop, i.systemWindowInsetRight, i.systemWindowInsetBottom)
            v.setPadding(l, t, r, b)
            i
        }
        if (Build.VERSION.SDK_INT >= 30) window.setDecorFitsSystemWindows(false)
        setContentView(scroll)
        if (!allowed()) requestPermissions(arrayOf(Manifest.permission.BLUETOOTH_CONNECT), ASK_BLUETOOTH)
    }

    override fun onStart() {
        super.onStart()
        LinkService.onChange = ::draw
        draw()
    }

    override fun onStop() {
        LinkService.onChange = null
        super.onStop()
    }

    // ---- Quyền ----

    private fun has(p: String) = checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED
    private fun allowed() = Build.VERSION.SDK_INT < 31 || has(Manifest.permission.BLUETOOTH_CONNECT)

    override fun onRequestPermissionsResult(code: Int, names: Array<String>, results: IntArray) {
        val ok = results.firstOrNull() == PackageManager.PERMISSION_GRANTED
        when (code) {
            ASK_SOUND -> {
                store.sound = ok
                if (!ok) Toast.makeText(this, "Android cần quyền ghi âm để lấy tiếng của máy.", Toast.LENGTH_LONG).show()
            }
            ASK_NOTE -> askScreen()
        }
        draw()
    }

    // ---- Vẽ ----

    /** Chỉ dựng lại phần có dữ liệu đổi, để không giật khi đang cuộn hoặc bấm. */
    private fun part(box: LinearLayout, data: Any?, build: LinearLayout.() -> Unit) {
        val now = data.toString()
        if (drawn[box] == now) return
        drawn[box] = now
        box.removeAllViews()
        box.build()
    }

    private fun draw() {
        val s = LinkService.running
        val phase = s?.phase ?: Phase.IDLE
        val name = s?.pc?.name.orEmpty()
        part(status, listOf(phase, name, s?.casting, s?.wifi, LinkService.message)) {
            val title = when (phase) {
                Phase.IDLE -> "Chưa kết nối"
                Phase.SEARCHING -> "Đang tìm $name"
                Phase.WAITING -> "Chờ máy tính cho phép"
                Phase.CONNECTED -> if (s?.casting == true) "Đang chiếu lên $name" else "Đã nối với $name"
            }
            val more = when {
                LinkService.message.isNotEmpty() -> LinkService.message
                phase == Phase.IDLE -> "Mở app trên máy tính, rồi chọn máy tính ở dưới."
                phase == Phase.WAITING -> "Bấm Cho phép trong app trên $name."
                phase == Phase.CONNECTED && s?.wifi == true -> "Qua Wi-Fi, hình nét và gửi tệp nhanh."
                phase == Phase.CONNECTED -> "Qua Bluetooth, hình nhỏ và chậm hơn. Cho hai máy vào chung một Wi-Fi để hình nét hơn."
                else -> "Có thể mất vài giây."
            }
            addView(text(title, 18f, bold = true), wide())
            addView(text(more, 14f, DIM), wide(top = 4))
            if (phase == Phase.CONNECTED) {
                if (s?.casting == true) addView(button("Dừng chiếu", true) { LinkService.stopCast(context) }, wide(top = 14))
                else addView(button("Chiếu màn hình", true) { beginCast() }, wide(top = 14))
                addView(button("Gửi tệp sang máy tính") { pickFiles() }, wide(top = 8))
            }
            if (phase != Phase.IDLE) addView(button(if (phase == Phase.CONNECTED) "Ngắt kết nối" else "Thôi") { LinkService.disconnect(context) }, wide(top = 8))
        }

        val adapter = getSystemService(BluetoothManager::class.java)?.adapter
        val on = allowed() && adapter?.isEnabled == true
        val known = store.pcs
        val trial = if (BuildConfig.DEBUG) listOf(Pc("tcp:10.0.2.2:8731", "Máy tính thử")) else emptyList()
        val list = known + ((if (on) paired(adapter!!) else emptyList()) + trial).filter { p -> known.none { it.address == p.address } }
        part(pcs, listOf(allowed(), on, list.map { it.address + it.name + it.key.isEmpty() }, phase, name)) {
            addView(text("Máy tính", 16f, bold = true), wide(bottom = 4))
            if (!allowed()) {
                addView(text("App cần quyền Thiết bị ở gần để dùng Bluetooth.", 14f, DIM), wide())
                addView(button("Cấp quyền") {
                    // Bị từ chối hai lần thì Android không hỏi nữa, phải vào phần cài đặt.
                    if (shouldShowRequestPermissionRationale(Manifest.permission.BLUETOOTH_CONNECT) || !askedBluetooth) {
                        askedBluetooth = true
                        requestPermissions(arrayOf(Manifest.permission.BLUETOOTH_CONNECT), ASK_BLUETOOTH)
                    } else appInfo()
                }, wide(top = 8))
                return@part
            }
            if (!on) {
                addView(text(if (adapter == null) "Điện thoại này không có Bluetooth." else "Bluetooth đang tắt.", 14f, DIM), wide())
                @SuppressLint("MissingPermission")
                if (adapter != null) addView(button("Bật Bluetooth") { startActivity(Intent(BluetoothAdapter.ACTION_REQUEST_ENABLE)) }, wide(top = 8))
            }
            for (p in list) {
                val mine = s?.pc?.address == p.address
                addView(row(p.name, if (mine) "Đang dùng" else if (p.key.isEmpty()) "Đã ghép đôi Bluetooth" else "Đã từng kết nối") {
                    if (p.key.isNotEmpty()) addView(button("Quên", small = true) { forget(p) })
                    if (!mine) addView(button("Nối", small = true) { connect(p) })
                }, wide())
            }
            if (on) {
                if (list.isEmpty()) addView(text("Chưa có máy tính nào. Mở phần Bluetooth trên máy tính để điện thoại thấy nó, rồi ghép đôi.", 14f, DIM), wide())
                addView(button("Ghép đôi máy tính mới") { startActivity(Intent(Settings.ACTION_BLUETOOTH_SETTINGS)) }, wide(top = 8))
            }
        }

        val controlled = ControlService.running != null
        part(control, controlled) {
            addView(text("Điều khiển từ máy tính", 16f, bold = true), wide(bottom = 4))
            if (controlled) {
                addView(text("Đang bật. Khi chiếu màn hình, máy tính bấm, vuốt và gõ chữ được trên điện thoại này. App ngân hàng có thể báo lỗi hoặc không mở khi quyền này bật, hãy tắt trước khi dùng.", 14f, DIM), wide())
                addView(button("Tắt quyền điều khiển") { ControlService.running?.disableSelf() }, wide(top = 8))
            } else {
                addView(text("Đang tắt, máy tính chỉ xem được. Bật lên để dùng chuột và bàn phím của máy tính trên điện thoại.", 14f, DIM), wide())
                addView(button("Bật quyền điều khiển") { allowControl() }, wide(top = 8))
            }
        }

        part(options, listOf(store.quality, store.sound, s?.casting)) {
            addView(text("Hình qua Wi-Fi", 16f, bold = true), wide(bottom = 8))
            val line = LinearLayout(context)
            for (q in Quality.entries) line.addView(button(q.label, q == store.quality) {
                store.quality = q
                if (LinkService.running?.casting == true) Toast.makeText(context, "Áp dụng từ lần chiếu sau.", Toast.LENGTH_SHORT).show()
                draw()
            }, LinearLayout.LayoutParams(0, -2, 1f).apply { if (q.ordinal > 0) leftMargin = dp(8) })
            addView(line, wide())
            @Suppress("UseSwitchCompatOrMaterialCode")
            addView(Switch(context).apply {
                text = "Chiếu cả tiếng"
                textSize = 15f
                setTextColor(TEXT)
                isChecked = store.sound
                minHeight = dp(48)
                setOnCheckedChangeListener { _, yes ->
                    if (yes && !has(Manifest.permission.RECORD_AUDIO)) requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), ASK_SOUND)
                    else store.sound = yes
                    drawn.remove(options)
                }
            }, wide(top = 8))
            addView(text("Một số app không cho thu tiếng. Đổi hình hay tiếng sẽ áp dụng từ lần chiếu sau.", 13f, DIM), wide())
        }

        val moving = s?.files?.transfers.orEmpty()
        val history = store.history
        part(files, listOf(moving.map { listOf(it.id, it.incoming, it.stop) }, history)) {
            addView(text("Tệp", 16f, bold = true), wide(bottom = 4))
            for (t in moving) {
                addView(row(t.name, "") { addView(button("Hủy", small = true) { s?.files?.cancel(t) }) }.apply { tag = t }, wide())
                addView(ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal).apply {
                    max = 1000
                    progressTintList = ColorStateList.valueOf(GREEN)
                    tag = t.id to t.incoming
                }, wide())
            }
            if (moving.isEmpty() && history.isEmpty()) addView(text("Tệp đã gửi và nhận sẽ hiện ở đây. Từ app khác, bấm Chia sẻ rồi chọn “Gửi sang máy tính”.", 14f, DIM), wide())
            for (h in history.take(50)) {
                val what = if (h.ok) (if (h.incoming) "Đã nhận" else "Đã gửi") else (if (h.incoming) "Nhận dở, đã bỏ" else "Gửi không thành công")
                val when_ = DateUtils.getRelativeTimeSpanString(h.at, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS)
                addView(row(h.name, "$what · ${Formatter.formatShortFileSize(context, h.size)} · $when_", !h.ok) {
                    if (h.uri != null) addView(button("Mở", small = true) { openFile(h) })
                    addView(button("Xóa", small = true) { remove(h) })
                }, wide())
            }
        }
        for (t in moving) {
            files.findViewWithTag<View>(t)?.findViewWithTag<TextView>("nho")?.text =
                "${if (t.incoming) "Đang nhận" else if (phase == Phase.CONNECTED) "Đang gửi" else "Chờ kết nối"} · ${Formatter.formatShortFileSize(this, t.done)} / ${Formatter.formatShortFileSize(this, t.size)}"
            files.findViewWithTag<ProgressBar>(t.id to t.incoming)?.progress = if (t.size > 0) (t.done * 1000 / t.size).toInt() else 0
        }
    }

    @SuppressLint("MissingPermission") // Chỉ gọi khi `allowed()`.
    private fun paired(adapter: BluetoothAdapter): List<Pc> = adapter.bondedDevices.orEmpty()
        .filter { it.bluetoothClass?.majorDeviceClass in setOf(BluetoothClass.Device.Major.COMPUTER, BluetoothClass.Device.Major.UNCATEGORIZED, null) }
        .map { Pc(it.address, it.name ?: it.address) }

    // ---- Việc ----

    private fun connect(p: Pc) {
        // Giữ lại khóa cũ nếu có, và đưa máy này lên đầu danh sách.
        store.remember(p)
        LinkService.connect(this, p.address)
    }

    private fun confirm(question: String, yes: String, act: () -> Unit) {
        AlertDialog.Builder(this).setMessage(question).setPositiveButton(yes) { _, _ -> act(); draw() }.setNegativeButton("Thôi", null).show()
    }

    private fun forget(p: Pc) = confirm("Quên “${p.name}”? Lần sau máy tính sẽ hỏi lại.", "Quên") {
        if (LinkService.running?.pc?.address == p.address) LinkService.disconnect(this)
        store.forget(p.address)
    }

    /** Android chỉ cho người dùng tự bật quyền này, app không bật hộ được. */
    private fun allowControl() {
        val steps = "1. Trong màn hình Trợ năng sắp mở, tìm “Điều khiển từ máy tính” (có máy để trong mục Ứng dụng đã cài) và bật lên." +
            if (Build.VERSION.SDK_INT >= 33) "\n\n2. Nếu Android báo “Cài đặt bị hạn chế”, quay lại đây, bấm “Thông tin app”, mở menu ⋮ ở góc trên, chọn “Cho phép cài đặt bị hạn chế”, rồi làm lại bước 1." else ""
        AlertDialog.Builder(this).setTitle("Bật quyền điều khiển").setMessage(steps)
            .setPositiveButton("Mở Trợ năng") { _, _ -> startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }
            .setNeutralButton("Thông tin app") { _, _ -> appInfo() }
            .setNegativeButton("Thôi", null).show()
    }

    private fun appInfo() = startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))

    private fun beginCast() {
        if (Build.VERSION.SDK_INT >= 33 && !has(Manifest.permission.POST_NOTIFICATIONS) && !askedNote) {
            askedNote = true
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), ASK_NOTE)
        } else askScreen()
    }

    private fun askScreen() {
        val m = getSystemService(MediaProjectionManager::class.java)
        val ask = if (Build.VERSION.SDK_INT >= 34) m.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay()) else m.createScreenCaptureIntent()
        @Suppress("DEPRECATION") startActivityForResult(ask, PICK_SCREEN)
    }

    private fun pickFiles() {
        val i = Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        @Suppress("DEPRECATION") startActivityForResult(i, PICK_FILES)
    }

    @Deprecated("Bản AndroidX cần thêm thư viện, ở đây không cần.")
    override fun onActivityResult(request: Int, result: Int, data: Intent?) {
        if (result != RESULT_OK || data == null) return
        when (request) {
            PICK_SCREEN -> LinkService.cast(this, result, data)
            PICK_FILES -> {
                val many = data.clipData
                val uris = if (many != null) (0 until many.itemCount).map { many.getItemAt(it).uri } else listOfNotNull(data.data)
                if (uris.isNotEmpty()) LinkService.send(this, uris)
            }
        }
    }

    private fun openFile(h: Entry) {
        val i = Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse(h.uri), h.mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        runCatching { startActivity(i) }.onFailure { Toast.makeText(this, "Không có app nào mở được tệp này, hoặc tệp đã bị xóa.", Toast.LENGTH_LONG).show() }
    }

    private fun remove(h: Entry) {
        fun gone() = synchronized(store) { store.history -= h }
        if (h.uri == null) { gone(); return draw() }
        AlertDialog.Builder(this).setMessage("Xóa “${h.name}”?")
            .setPositiveButton("Xóa cả tệp") { _, _ -> runCatching { contentResolver.delete(Uri.parse(h.uri), null, null) }; gone(); draw() }
            .setNeutralButton("Chỉ xóa khỏi danh sách") { _, _ -> gone(); draw() }
            .setNegativeButton("Thôi", null).show()
    }

    // ---- Mảnh giao diện ----

    private fun dp(n: Int) = (n * density).toInt()
    private fun column() = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
    private fun wide(top: Int = 0, bottom: Int = 0) = LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(top); bottomMargin = dp(bottom) }
    private fun round(color: Int, radius: Int) = GradientDrawable().apply { setColor(color); cornerRadius = radius * density }

    private fun text(s: String, size: Float, color: Int = TEXT, bold: Boolean = false) = TextView(this).apply {
        text = s
        textSize = size
        setTextColor(color)
        if (bold) typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    }

    private fun button(label: String, main: Boolean = false, small: Boolean = false, act: () -> Unit) = Button(this, null, 0).apply {
        text = label
        textSize = if (small) 14f else 16f
        gravity = Gravity.CENTER
        isClickable = true
        isFocusable = true
        setTextColor(if (main) BACK else TEXT)
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        minHeight = dp(48)
        setPadding(dp(14), 0, dp(14), 0)
        background = RippleDrawable(ColorStateList.valueOf(0x40FFFFFF), round(if (main) GREEN else if (small) 0 else PLAIN, 8), round(-1, 8))
        setOnClickListener { act() }
    }

    private fun row(title: String, more: String, bad: Boolean = false, buttons: LinearLayout.() -> Unit) = LinearLayout(this).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, dp(6), 0, dp(6))
        addView(column().apply {
            addView(text(title, 15f))
            addView(text(more, 13f, if (bad) BAD else DIM).apply { tag = "nho" })
        }, LinearLayout.LayoutParams(0, -2, 1f))
        buttons()
    }
}
