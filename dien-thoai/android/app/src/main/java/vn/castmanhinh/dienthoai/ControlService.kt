package vn.castmanhinh.dienthoai

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.accessibilityservice.GestureDescription.StrokeDescription
import android.graphics.Path
import android.graphics.Point
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.InputType
import android.view.KeyEvent
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import org.json.JSONArray
import org.json.JSONObject

/**
 * Chạm, vuốt và gõ chữ thay cho người dùng, theo lệnh của máy tính đang xem màn hình.
 * Người dùng phải tự bật trong phần Trợ năng của Android; `LinkService` chỉ chuyển lệnh tới khi đang chiếu.
 */
class ControlService : AccessibilityService() {
    companion object {
        @Volatile var running: ControlService? = null
            private set
    }

    private val main = Handler(Looper.getMainLooper())

    override fun onServiceConnected() {
        running = this
        LinkService.running?.controlChanged()
        LinkService.changed()
    }

    override fun onUnbind(i: android.content.Intent?): Boolean {
        running = null
        LinkService.running?.controlChanged()
        LinkService.changed()
        return super.onUnbind(i)
    }

    override fun onAccessibilityEvent(e: AccessibilityEvent?) {}
    override fun onInterrupt() {}

    /** `screen` là cỡ màn hình lúc này; tọa độ trong lệnh là phần của cạnh, từ 0 tới 1. */
    fun input(events: JSONArray, screen: Point) = main.post {
        for (i in 0 until events.length()) {
            val e = events.optJSONObject(i) ?: continue
            when (e.optString("k")) {
                "down", "move", "up" -> touch(e, screen)
                "text" -> type(e.optInt("del").coerceIn(0, 10_000), e.optString("add").take(10_000))
                "key" -> key(e.optString("v"))
            }
        }
        pump()
    }

    /** Máy tính ngắt hoặc hết chiếu khi ngón tay còn đang giữ thì nhấc lên. */
    fun release() = main.post {
        val last = waiting.lastOrNull() ?: at
        if (stroke != null || waiting.isNotEmpty()) waiting.addLast(Dot(last.x, last.y, last.ms, 'u'))
        pump()
    }

    // ---- Chạm ----

    /** `what`: d chạm xuống, m di chuyển, u nhấc lên. `ms` theo đồng hồ máy tính, chỉ dùng để tính tốc độ. */
    private class Dot(val x: Float, val y: Float, val ms: Double, val what: Char)

    private val waiting = ArrayDeque<Dot>()
    private var stroke: StrokeDescription? = null
    private var at = Dot(0f, 0f, 0.0, 'u')
    private var busy = false

    private fun touch(e: JSONObject, screen: Point) {
        val x = e.optDouble("x", -1.0)
        val y = e.optDouble("y", -1.0)
        if (x !in 0.0..1.0 || y !in 0.0..1.0) return
        waiting.addLast(Dot((x * (screen.x - 1)).toFloat(), (y * (screen.y - 1)).toFloat(), e.optDouble("ms", 0.0), e.optString("k")[0]))
    }

    /**
     * Android nhận thao tác theo từng đoạn. Mỗi đoạn gom các điểm đang chờ, và đoạn sau nối tiếp đoạn
     * trước, nên ngón tay ảo bám theo chuột thay vì chờ nhả chuột mới vuốt.
     */
    private fun pump() {
        if (busy) return
        if (stroke == null) {
            while (waiting.isNotEmpty() && waiting.first().what != 'd') waiting.removeFirst()
            at = waiting.removeFirstOrNull() ?: return
        } else if (waiting.isEmpty()) return
        val path = Path().apply { moveTo(at.x, at.y) }
        val began = at.ms
        var up = false
        while (waiting.isNotEmpty() && !up) {
            // Lần chạm mới tới mà lần trước chưa nhấc: coi như đã nhấc.
            if (waiting.first().what == 'd') { up = true; break }
            val d = waiting.removeFirst()
            if (d.x != at.x || d.y != at.y) path.lineTo(d.x, d.y)
            at = d
            up = d.what == 'u'
        }
        val before = stroke
        // Giữ đúng tốc độ tay để cú hất còn đà, nhưng không để trễ dồn lại.
        val time = (at.ms - began).toLong().coerceIn(if (before == null && up) 40 else 10, 250)
        val next = runCatching { before?.continueStroke(path, 0, time, !up) ?: StrokeDescription(path, 0, time, !up) }.getOrNull()
        stroke = if (up) null else next
        busy = next != null && dispatchGesture(GestureDescription.Builder().addStroke(next).build(), object : GestureResultCallback() {
            override fun onCompleted(g: GestureDescription?) { busy = false; pump() }
            // Người dùng chạm tay thật vào màn hình thì Android hủy thao tác của máy tính.
            override fun onCancelled(g: GestureDescription?) {
                if (BuildConfig.DEBUG) android.util.Log.d("cast", "thao tác bị hủy")
                busy = false
                stroke = null
                pump()
            }
        }, main)
        if (!busy) stroke = null
    }

    // ---- Phím ----

    private fun key(v: String) {
        when (v) {
            "back" -> performGlobalAction(GLOBAL_ACTION_BACK)
            "home" -> performGlobalAction(GLOBAL_ACTION_HOME)
            "recents" -> performGlobalAction(GLOBAL_ACTION_RECENTS)
            "notes" -> performGlobalAction(GLOBAL_ACTION_NOTIFICATIONS)
            "enter" -> enter()
            "left" -> press(KeyEvent.KEYCODE_DPAD_LEFT)
            "right" -> press(KeyEvent.KEYCODE_DPAD_RIGHT)
            "up" -> press(KeyEvent.KEYCODE_DPAD_UP)
            "down" -> press(KeyEvent.KEYCODE_DPAD_DOWN)
            "delete" -> press(KeyEvent.KEYCODE_FORWARD_DEL)
            "tab" -> press(KeyEvent.KEYCODE_TAB)
        }
    }

    /** Ô đang gõ, qua đường nhập liệu có từ Android 13. */
    private fun editor() = if (Build.VERSION.SDK_INT >= 33) inputMethod?.takeIf { it.currentInputStarted }?.currentInputConnection else null

    /** `refresh` đọc thẳng từ app đang mở. Bản Android nhớ đệm có thể cũ, gõ nhanh thì chữ sau đè chữ trước. */
    private fun field(): AccessibilityNodeInfo? = findFocus(AccessibilityNodeInfo.FOCUS_INPUT)?.takeIf { it.refresh() && it.isEditable }

    private fun press(code: Int) {
        if (Build.VERSION.SDK_INT < 33) return moveCursor(code)
        val to = editor() ?: return moveCursor(code)
        if (code == KeyEvent.KEYCODE_DPAD_LEFT || code == KeyEvent.KEYCODE_DPAD_RIGHT || code == KeyEvent.KEYCODE_FORWARD_DEL) {
            // Phím giả tới ô chữ chậm hơn chữ gửi thẳng, nên chữ gõ ngay sau mũi tên sẽ nằm sai chỗ.
            // Dời con trỏ qua cùng một đường với chữ thì giữ đúng thứ tự.
            val near = to.getSurroundingText(2, 2, 0)
            if (near != null && near.offset >= 0) {
                val from = minOf(near.selectionStart, near.selectionEnd)
                val till = maxOf(near.selectionStart, near.selectionEnd)
                val text = near.text
                // Một biểu tượng cảm xúc chiếm hai ký tự.
                val before = if (from >= 2 && Character.isSurrogatePair(text[from - 2], text[from - 1])) 2 else minOf(1, from)
                val after = if (till + 1 < text.length && Character.isSurrogatePair(text[till], text[till + 1])) 2 else minOf(1, text.length - till)
                val base = near.offset
                when {
                    code == KeyEvent.KEYCODE_FORWARD_DEL -> if (from != till) to.commitText("", 1, null) else if (after > 0) to.deleteSurroundingText(0, after)
                    code == KeyEvent.KEYCODE_DPAD_LEFT -> (base + if (from != till) from else from - before).let { to.setSelection(it, it) }
                    else -> (base + if (from != till) till else till + after).let { to.setSelection(it, it) }
                }
                return
            }
        }
        to.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, code))
        to.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, code))
    }

    private fun type(del: Int, add: String) {
        val to = editor()
        if (Build.VERSION.SDK_INT >= 33 && to != null) {
            val chosen = to.getSurroundingText(0, 0, 0)?.let { it.selectionStart != it.selectionEnd } == true
            // Đang bôi đen thì phím xóa đầu tiên xóa phần bôi đen.
            if (chosen && del > 0) to.commitText("", 1, null)
            val left = if (chosen && del > 0) del - 1 else del
            if (left > 0) to.deleteSurroundingText(left, 0)
            if (add.isNotEmpty()) to.commitText(add, 1, null)
            return
        }
        edit { text, from, till ->
            val start = if (from != till && del > 0) from else maxOf(0, from - del)
            text.substring(0, start) + add + text.substring(till) to start + add.length
        }
    }

    /** Android 10 tới 12: thay cả nội dung ô rồi đặt lại con trỏ. */
    private fun edit(change: (String, Int, Int) -> Pair<String, Int>) {
        val f = field() ?: return
        // Ô mật khẩu chỉ cho đọc dấu chấm, thay nội dung sẽ làm hỏng phần đã gõ.
        if (f.isPassword && !f.text.isNullOrEmpty() && !f.isShowingHintText) return
        val text = if (f.isShowingHintText) "" else f.text?.toString().orEmpty()
        val a = f.textSelectionStart.let { if (it in 0..text.length) it else text.length }
        val b = f.textSelectionEnd.let { if (it in 0..text.length) it else text.length }
        val (now, cursor) = change(text, minOf(a, b), maxOf(a, b))
        if (now != text) f.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT,
            Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, now) })
        f.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, Bundle().apply {
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, cursor)
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, cursor)
        })
    }

    private fun moveCursor(code: Int) = edit { text, from, till ->
        when (code) {
            KeyEvent.KEYCODE_DPAD_LEFT -> text to maxOf(0, from - 1)
            KeyEvent.KEYCODE_DPAD_RIGHT -> text to minOf(text.length, till + 1)
            KeyEvent.KEYCODE_FORWARD_DEL -> text.removeRange(from, if (from != till) till else minOf(text.length, from + 1)) to from
            else -> text to till
        }
    }

    private fun enter() {
        val to = editor()
        if (BuildConfig.DEBUG) android.util.Log.d("cast", "Enter, có đường nhập liệu: ${to != null}")
        if (Build.VERSION.SDK_INT >= 33 && to != null) {
            val info = inputMethod?.currentInputEditorInfo
            val options = info?.imeOptions ?: 0
            val action = options and EditorInfo.IME_MASK_ACTION
            val plain = options and EditorInfo.IME_FLAG_NO_ENTER_ACTION != 0 || action == EditorInfo.IME_ACTION_NONE || action == EditorInfo.IME_ACTION_UNSPECIFIED
            val lines = (info?.inputType ?: 0) and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT &&
                (info?.inputType ?: 0) and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0
            return when {
                !plain -> to.performEditorAction(action)
                lines -> to.commitText("\n", 1, null)
                else -> press(KeyEvent.KEYCODE_ENTER)
            }
        }
        val f = field() ?: return
        if (f.isMultiLine) type(0, "\n")
        else if (Build.VERSION.SDK_INT >= 30) f.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id)
    }
}
