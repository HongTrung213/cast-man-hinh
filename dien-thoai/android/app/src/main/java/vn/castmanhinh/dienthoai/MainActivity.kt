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
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.content.res.ColorStateList
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.text.SpannableString
import android.text.format.DateUtils
import android.text.format.Formatter
import android.text.style.AbsoluteSizeSpan
import android.text.style.ForegroundColorSpan
import android.text.style.ImageSpan
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.widget.Button
import android.widget.CompoundButton
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.RadioButton
import android.widget.ScrollView
import android.widget.Switch
import android.widget.TextView
import android.widget.Toast
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher

private const val ASK_BLUETOOTH = 1
private const val ASK_SOUND = 2
private const val ASK_NOTE = 3
private const val PICK_FILES = 11
private const val PICK_SCREEN = 12

class MainActivity : Activity() {
    private lateinit var store: Store
    private lateinit var status: LinearLayout
    private lateinit var control: LinearLayout
    private lateinit var pcs: LinearLayout
    private lateinit var files: LinearLayout
    private lateinit var picture: LinearLayout
    private lateinit var pages: List<View>
    private lateinit var tabs: List<LinearLayout>
    private var tab = 0
    private val drawn = HashMap<View, String>()
    private var askedBluetooth = false
    private var askedNote = false
    private val medium = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    private val density get() = resources.displayMetrics.density

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        store = Store(this)
        status = column().apply { background = round(color(R.color.surface), 16); setPadding(dp(20), dp(20), dp(20), dp(20)) }
        control = column()
        pcs = column()
        files = column()
        picture = column()
        pages = listOf(page("Điện thoại lên máy tính", status, control, pcs), page("Tệp", files), page("Cài đặt", picture))
        val body = FrameLayout(this)
        for (p in pages) body.addView(p)
        tabs = listOf("Kết nối" to R.drawable.ic_noi, "Tệp" to R.drawable.ic_tep, "Cài đặt" to R.drawable.ic_cai_dat).mapIndexed { i, (label, icon) -> tabButton(label, icon) { show(i) } }
        val menu = LinearLayout(this).apply { setBackgroundColor(color(R.color.surface)); gravity = Gravity.CENTER_HORIZONTAL }
        for (t in tabs) menu.addView(t, LinearLayout.LayoutParams(0, -2, 1f))
        val all = column().apply {
            setBackgroundColor(color(R.color.bg))
            addView(body, LinearLayout.LayoutParams(-1, 0, 1f))
            addView(View(context).apply { setBackgroundColor(color(R.color.line)) }, LinearLayout.LayoutParams(-1, maxOf(1, dp(1))))
            addView(menu, wide())
        }
        all.setOnApplyWindowInsetsListener { v, i ->
            val (l, t, r, b) = if (Build.VERSION.SDK_INT >= 30) i.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout()).run { listOf(left, top, right, bottom) }
            else @Suppress("DEPRECATION") listOf(i.systemWindowInsetLeft, i.systemWindowInsetTop, i.systemWindowInsetRight, i.systemWindowInsetBottom)
            v.setPadding(l, t, r, 0)
            menu.setPadding(0, 0, 0, b)
            i
        }
        if (Build.VERSION.SDK_INT >= 30) window.setDecorFitsSystemWindows(false)
        else @Suppress("DEPRECATION") { all.systemUiVisibility = View.SYSTEM_UI_FLAG_LAYOUT_STABLE or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN or
            if (resources.getBoolean(R.bool.light_bars)) View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR else 0 }
        setContentView(all)
        show(state?.getInt("tab") ?: 0)
        if (!allowed()) requestPermissions(arrayOf(Manifest.permission.BLUETOOTH_CONNECT), ASK_BLUETOOTH)
    }

    override fun onSaveInstanceState(out: Bundle) {
        super.onSaveInstanceState(out)
        out.putInt("tab", tab)
    }

    private fun show(i: Int) {
        tab = i
        pages.forEachIndexed { n, p -> p.visibility = if (n == i) View.VISIBLE else View.GONE }
        tabs.forEachIndexed { n, t ->
            val on = n == i
            t.isSelected = on
            val tint = color(if (on) R.color.accent else R.color.dim)
            (t.getChildAt(0) as ImageView).apply { imageTintList = ColorStateList.valueOf(tint); background = if (on) round(color(R.color.soft), 16) else null }
            (t.getChildAt(1) as TextView).setTextColor(tint)
        }
        if (Build.VERSION.SDK_INT >= 33) {
            // Quay lại từ thẻ khác thì về thẻ đầu, ở thẻ đầu mới rời app.
            onBackInvokedDispatcher.unregisterOnBackInvokedCallback(toFirst)
            if (i != 0) onBackInvokedDispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, toFirst)
        }
    }

    private val toFirst by lazy { @Suppress("NewApi") OnBackInvokedCallback { show(0) } }

    @Deprecated("Chỉ còn dùng trên Android 12 trở xuống.")
    override fun onBackPressed() = if (tab != 0) show(0) else @Suppress("DEPRECATION") super.onBackPressed()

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
            val icon = when (phase) {
                Phase.IDLE -> R.drawable.ic_lien_ket
                Phase.SEARCHING -> R.drawable.ic_tim
                Phase.WAITING -> R.drawable.ic_cho
                Phase.CONNECTED -> if (s?.casting == true) R.drawable.ic_noi else R.drawable.ic_may_tinh
            }
            val on = phase == Phase.CONNECTED
            addView(LinearLayout(context).apply {
                gravity = Gravity.CENTER_VERTICAL
                addView(icon(icon, if (on) R.color.on_accent else R.color.dim).apply { background = round(color(if (on) R.color.accent else R.color.raised), 24); setPadding(dp(12), dp(12), dp(12), dp(12)) },
                    LinearLayout.LayoutParams(dp(48), dp(48)).apply { rightMargin = dp(16) })
                addView(column().apply {
                    addView(text(title, 20f, bold = true))
                    addView(text(more, 14f, R.color.dim), wide(top = 2))
                }, LinearLayout.LayoutParams(0, -2, 1f))
            }, wide())
            if (phase == Phase.CONNECTED) {
                if (s?.casting == true) addView(button("Dừng chiếu", Look.STOP, R.drawable.ic_dung) { LinkService.stopCast(context) }, wide(top = 20))
                else addView(button("Chiếu màn hình", Look.MAIN, R.drawable.ic_noi) { beginCast() }, wide(top = 20))
                addView(button("Gửi tệp sang máy tính", icon = R.drawable.ic_gui) { pickFiles() }, wide(top = 8))
            }
            if (phase != Phase.IDLE) addView(button(if (phase == Phase.CONNECTED) "Ngắt kết nối" else "Thôi", Look.QUIET) { LinkService.disconnect(context) }, wide(top = 8))
        }

        val adapter = getSystemService(BluetoothManager::class.java)?.adapter
        val on = allowed() && adapter?.isEnabled == true
        val known = store.pcs
        val trial = if (BuildConfig.DEBUG) listOf(Pc("tcp:10.0.2.2:8731", "Máy tính thử")) else emptyList()
        val list = known + ((if (on) paired(adapter!!) else emptyList()) + trial).filter { p -> known.none { it.address == p.address } }
        part(pcs, listOf(allowed(), on, list.map { it.address + it.name + it.key.isEmpty() }, phase, name)) {
            addView(heading("Máy tính"), wide(bottom = 8))
            val card = card()
            addView(card, wide())
            if (!allowed()) {
                card.addView(note("App cần quyền Thiết bị ở gần để dùng Bluetooth."), wide())
                card.addView(button("Cấp quyền", Look.MAIN) {
                    // Bị từ chối hai lần thì Android không hỏi nữa, phải vào phần cài đặt.
                    if (shouldShowRequestPermissionRationale(Manifest.permission.BLUETOOTH_CONNECT) || !askedBluetooth) {
                        askedBluetooth = true
                        requestPermissions(arrayOf(Manifest.permission.BLUETOOTH_CONNECT), ASK_BLUETOOTH)
                    } else appInfo()
                }, inside())
                return@part
            }
            for (p in list) {
                val mine = s?.pc?.address == p.address
                card.row(R.drawable.ic_may_tinh, p.name, if (mine) "Đang dùng" else if (p.key.isEmpty()) "Đã ghép đôi Bluetooth" else "Đã từng kết nối") {
                    if (p.key.isNotEmpty()) addView(iconButton(R.drawable.ic_thung_rac, "Quên ${p.name}") { forget(p) })
                    if (!mine) addView(button("Nối", Look.SOFT) { connect(p) }, LinearLayout.LayoutParams(-2, -2).apply { leftMargin = dp(4) })
                }
            }
            if (!on) {
                card.addView(note(if (adapter == null) "Điện thoại này không có Bluetooth." else "Bluetooth đang tắt."), wide())
                @SuppressLint("MissingPermission")
                if (adapter != null) card.addView(button("Bật Bluetooth", Look.MAIN, R.drawable.ic_bluetooth) { system(Intent(BluetoothAdapter.ACTION_REQUEST_ENABLE)) }, inside())
            } else {
                if (list.isEmpty()) card.addView(note("Chưa có máy tính nào. Mở phần Bluetooth trên máy tính để điện thoại thấy nó, rồi ghép đôi."), wide())
                card.addView(button("Ghép đôi máy tính mới", icon = R.drawable.ic_them) { system(Intent(Settings.ACTION_BLUETOOTH_SETTINGS)) }, inside())
            }
        }

        val controlled = ControlService.running != null
        part(control, controlled) {
            val card = card()
            addView(card, wide())
            card.row(R.drawable.ic_dieu_khien, "Điều khiển từ máy tính", if (controlled) "Đang bật" else "Đang tắt, máy tính chỉ xem được", if (controlled) R.color.ok else R.color.dim) {}
            card.addView(note(if (controlled) "Khi chiếu, máy tính bấm, vuốt và gõ chữ được trên điện thoại này. App ngân hàng có thể báo lỗi hoặc không mở khi quyền này bật, hãy tắt trước khi dùng."
                else "Bật lên để dùng chuột và bàn phím của máy tính trên điện thoại.").apply { setPadding(dp(16), 0, dp(16), 0) }, wide())
            card.addView(if (controlled) button("Tắt quyền điều khiển") { ControlService.running?.disableSelf() }
                else button("Bật quyền điều khiển", Look.SOFT) { allowControl() }, inside())
        }

        part(picture, listOf(store.quality, store.sound)) {
            addView(heading("Hình qua Wi-Fi"), wide(bottom = 8))
            val card = card()
            addView(card, wide())
            for (q in Quality.entries) card.item(RadioButton(context).apply {
                text = lines(q.label, "${q.side}p, ${q.fps} hình/giây" + if (q == Quality.LIGHT) ", ít hao pin nhất" else "")
                isChecked = q == store.quality
                setOnClickListener { store.quality = q; later(); draw() }
            })
            addView(note("Qua Bluetooth thì hình luôn ở mức 480p.").apply { setPadding(dp(16), dp(8), dp(16), 0) }, wide())
            addView(heading("Tiếng"), wide(top = 24, bottom = 8))
            val sound = card()
            addView(sound, wide())
            @Suppress("UseSwitchCompatOrMaterialCode")
            sound.item(Switch(context).apply {
                text = lines("Chiếu cả tiếng", "Một số app không cho thu tiếng.")
                isChecked = store.sound
                setOnCheckedChangeListener { _, yes ->
                    if (yes && !has(Manifest.permission.RECORD_AUDIO)) requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), ASK_SOUND)
                    else { store.sound = yes; later() }
                    drawn.remove(picture)
                }
            })
        }

        val moving = s?.files?.transfers.orEmpty()
        val history = store.history
        part(files, listOf(phase == Phase.CONNECTED, moving.map { listOf(it.id, it.incoming, it.stop) }, history)) {
            if (phase == Phase.CONNECTED) addView(button("Chọn tệp để gửi", Look.MAIN, R.drawable.ic_gui) { pickFiles() }, wide(bottom = 16))
            val card = card()
            addView(card, wide())
            for (t in moving) {
                card.row(icon(t.name), t.name, "") { addView(iconButton(R.drawable.ic_ngat, "Hủy ${t.name}") { s?.files?.cancel(t) }) }.tag = t
                card.addView(ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal).apply {
                    max = 1000
                    progressTintList = ColorStateList.valueOf(color(R.color.accent))
                    progressBackgroundTintList = ColorStateList.valueOf(color(R.color.edge))
                    tag = t.id to t.incoming
                }, wide(bottom = 8).apply { leftMargin = dp(56); rightMargin = dp(16) })
            }
            if (moving.isEmpty() && history.isEmpty()) card.addView(column().apply {
                gravity = Gravity.CENTER_HORIZONTAL
                setPadding(dp(24), dp(40), dp(24), dp(40))
                addView(icon(R.drawable.ic_tep, R.color.dim), LinearLayout.LayoutParams(dp(40), dp(40)))
                addView(text("Chưa có tệp nào", 16f, bold = true), LinearLayout.LayoutParams(-2, -2).apply { topMargin = dp(12) })
                addView(text("Tệp đã gửi và nhận sẽ hiện ở đây. Từ app khác, bấm Chia sẻ rồi chọn “Gửi sang máy tính”.", 14f, R.color.dim).apply { gravity = Gravity.CENTER }, wide(top = 4))
            }, wide())
            for (h in history.take(50)) {
                val what = if (h.ok) (if (h.incoming) "Đã nhận" else "Đã gửi") else (if (h.incoming) "Nhận dở, đã bỏ" else "Gửi không thành công")
                val when_ = DateUtils.getRelativeTimeSpanString(h.at, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS)
                card.row(icon(h.name), h.name, "$what · ${Formatter.formatShortFileSize(context, h.size)} · $when_", if (h.ok) R.color.dim else R.color.bad) {
                    if (h.uri != null) addView(iconButton(R.drawable.ic_mo, "Mở ${h.name}") { openFile(h) })
                    addView(iconButton(R.drawable.ic_thung_rac, "Xóa ${h.name}") { remove(h) })
                }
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
            .setPositiveButton("Mở Trợ năng") { _, _ -> system(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }
            .setNeutralButton("Thông tin app") { _, _ -> appInfo() }
            .setNegativeButton("Thôi", null).show()
    }

    private fun appInfo() = system(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))

    /** Vài máy bỏ bớt màn hình cài đặt của Android, khi đó báo cho người dùng chứ không để app văng. */
    private fun system(i: Intent) {
        runCatching { startActivity(i) }.onFailure { Toast.makeText(this, "Máy này không mở được từ đây. Hãy vào phần Cài đặt của máy.", Toast.LENGTH_LONG).show() }
    }

    private fun later() {
        if (LinkService.running?.casting == true) Toast.makeText(this, "Áp dụng từ lần chiếu sau.", Toast.LENGTH_SHORT).show()
    }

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
    private fun color(id: Int) = getColor(id)
    private fun column() = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
    private fun wide(top: Int = 0, bottom: Int = 0) = LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(top); bottomMargin = dp(bottom) }
    /** Lề của nút nằm trong thẻ. */
    private fun inside() = wide(top = 12, bottom = 16).apply { leftMargin = dp(16); rightMargin = dp(16) }
    private fun round(color: Int, radius: Int) = GradientDrawable().apply { setColor(color); cornerRadius = radius * density }

    /** Một thẻ cuộn được. Màn hình rộng thì nội dung giữ bề ngang vừa đọc và nằm giữa. */
    private fun page(title: String, vararg parts: View) = ScrollView(this).apply {
        val side = maxOf(16, (resources.configuration.screenWidthDp - 600) / 2)
        isFillViewport = true
        addView(column().apply {
            setPadding(dp(side), dp(16), dp(side), dp(24))
            addView(text(title, 24f, bold = true).apply { isAccessibilityHeading = true }, wide(bottom = 16))
            for (p in parts) addView(p, wide(bottom = 24))
        })
    }

    private fun card() = column().apply { background = round(color(R.color.surface), 16); clipToOutline = true }

    private fun text(s: CharSequence, size: Float, tint: Int = R.color.text, bold: Boolean = false) = TextView(this).apply {
        text = s
        textSize = size
        setTextColor(color(tint))
        if (bold) typeface = medium
    }

    private fun heading(s: String) = text(s, 16f, bold = true).apply { isAccessibilityHeading = true }
    private fun note(s: String) = text(s, 14f, R.color.dim).apply { setPadding(dp(16), dp(16), dp(16), 0) }

    /** Hai dòng chữ cho nút chọn và công tắc: tên, rồi giải thích nhỏ hơn. */
    private fun lines(title: String, more: String) = SpannableString("$title\n$more").apply {
        setSpan(AbsoluteSizeSpan(14, true), title.length + 1, length, 0)
        setSpan(ForegroundColorSpan(color(R.color.dim)), title.length + 1, length, 0)
    }

    private fun LinearLayout.item(v: CompoundButton) {
        if (childCount > 0) addLine()
        v.textSize = 16f
        v.setTextColor(color(R.color.text))
        v.minHeight = dp(64)
        v.setPadding(dp(if (v is RadioButton) 12 else 16), dp(8), dp(16), dp(8))
        val tint = ColorStateList(arrayOf(intArrayOf(android.R.attr.state_checked), intArrayOf()), intArrayOf(color(R.color.accent), color(R.color.edge)))
        if (v is Switch) { v.thumbTintList = tint; v.trackTintList = tint } else v.buttonTintList = tint
        // Chừa lề trái cho nút tròn, vì phần đệm chỉ đẩy chữ.
        addView(v, wide().apply { if (v is RadioButton) leftMargin = dp(12) })
    }

    private fun icon(id: Int, tint: Int) = ImageView(this).apply {
        setImageResource(id)
        imageTintList = ColorStateList.valueOf(color(tint))
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    /** Icon theo đuôi tệp. */
    private fun icon(name: String) = when (name.substringAfterLast('.').lowercase()) {
        "jpg", "jpeg", "png", "gif", "webp", "heic", "bmp" -> R.drawable.ic_anh
        "mp4", "mov", "mkv", "webm", "avi", "3gp" -> R.drawable.ic_video
        "mp3", "m4a", "wav", "flac", "ogg", "aac", "opus" -> R.drawable.ic_nhac
        "pdf", "doc", "docx", "txt", "xls", "xlsx", "ppt", "pptx", "csv" -> R.drawable.ic_van_ban
        "zip", "rar", "7z", "gz" -> R.drawable.ic_nen
        else -> R.drawable.ic_khac
    }

    private enum class Look { MAIN, SOFT, PLAIN, QUIET, STOP }

    private fun button(label: String, look: Look = Look.PLAIN, icon: Int = 0, act: () -> Unit) = Button(this, null, 0).apply {
        val ink = color(when (look) { Look.MAIN -> R.color.on_accent; Look.SOFT -> R.color.accent; Look.STOP -> R.color.bad; else -> R.color.text })
        // Dấu cách cứng giữ khoảng giữa icon và chữ mà cả hai vẫn nằm giữa nút.
        text = if (icon == 0) label else SpannableString("  $label").apply {
            val d = getDrawable(icon)!!.mutate().apply { setTint(ink); setBounds(0, 0, dp(22), dp(22)) }
            setSpan(MiddleIcon(d), 0, 1, 0)
        }
        contentDescription = label
        textSize = 16f
        gravity = Gravity.CENTER
        isClickable = true
        isFocusable = true
        setTextColor(ink)
        typeface = medium
        minHeight = dp(48)
        setPadding(dp(18), dp(8), dp(18), dp(8))
        val fill = when (look) { Look.MAIN -> color(R.color.accent); Look.SOFT -> color(R.color.soft); Look.QUIET -> 0; else -> color(R.color.raised) }
        background = RippleDrawable(ColorStateList.valueOf(ink and 0xFFFFFF or 0x30000000), round(fill, 12), round(-1, 12))
        setOnClickListener { act() }
    }

    /** Căn icon giữa chiều cao dòng; kiểu căn sẵn của Android lệch với chữ. */
    private class MiddleIcon(d: Drawable) : ImageSpan(d) {
        override fun getSize(p: Paint, t: CharSequence?, a: Int, b: Int, m: Paint.FontMetricsInt?) = drawable.bounds.width()
        override fun draw(c: Canvas, t: CharSequence?, a: Int, b: Int, x: Float, top: Int, y: Int, bottom: Int, p: Paint) {
            val f = p.fontMetrics
            c.save()
            c.translate(x, y + (f.ascent + f.descent - drawable.bounds.height()) / 2)
            drawable.draw(c)
            c.restore()
        }
    }

    private fun iconButton(id: Int, label: String, act: () -> Unit) = icon(id, R.color.dim).apply {
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_YES
        contentDescription = label
        tooltipText = label
        layoutParams = LinearLayout.LayoutParams(dp(48), dp(48))
        setPadding(dp(12), dp(12), dp(12), dp(12))
        background = RippleDrawable(ColorStateList.valueOf(color(R.color.line)), null, round(-1, 24))
        isFocusable = true
        setOnClickListener { act() }
    }

    private fun tabButton(label: String, id: Int, act: () -> Unit) = column().apply {
        gravity = Gravity.CENTER
        minimumHeight = dp(64)
        addView(icon(id, R.color.dim).apply { setPadding(dp(20), dp(4), dp(20), dp(4)) }, LinearLayout.LayoutParams(dp(64), dp(32)))
        addView(text(label, 12f, R.color.dim).apply { typeface = medium; setPadding(0, dp(4), 0, 0) }, LinearLayout.LayoutParams(-2, -2))
        background = RippleDrawable(ColorStateList.valueOf(color(R.color.line)), null, null)
        isFocusable = true
        setOnClickListener { act() }
    }

    private fun LinearLayout.addLine() = addView(View(context).apply { setBackgroundColor(color(R.color.line)) }, LinearLayout.LayoutParams(-1, maxOf(1, dp(1))).apply { leftMargin = dp(16) })

    private fun LinearLayout.row(id: Int, title: String, more: String, tint: Int = R.color.dim, buttons: LinearLayout.() -> Unit): View {
        if (childCount > 0) addLine()
        val line = LinearLayout(context).apply {
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(64)
            setPadding(dp(16), dp(8), dp(8), dp(8))
            addView(icon(id, R.color.dim), LinearLayout.LayoutParams(dp(24), dp(24)).apply { rightMargin = dp(16) })
            addView(column().apply {
                addView(text(title, 16f))
                addView(text(more, 14f, tint).apply { tag = "nho" })
            }, LinearLayout.LayoutParams(0, -2, 1f))
            buttons()
        }
        addView(line, wide())
        return line
    }
}
