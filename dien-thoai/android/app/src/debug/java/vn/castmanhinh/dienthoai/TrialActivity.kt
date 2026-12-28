package vn.castmanhinh.dienthoai

import android.app.Activity
import android.os.Bundle
import android.text.InputType
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView

/** Chỉ có trong bản debug: ô chữ để bài thử gõ vào từ máy tính. Thêm `--ez mat true` thì là ô mật khẩu. */
class TrialActivity : Activity() {
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        val page = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(40, 300, 40, 40); setBackgroundColor(0xFF224466.toInt()) }
        val seen = TextView(this).apply { text = "chưa gõ"; textSize = 20f; setTextColor(-1) }
        page.addView(seen)
        fun box(name: String, type: Int) = page.addView(EditText(this).apply {
            hint = name
            inputType = InputType.TYPE_CLASS_TEXT or type
            imeOptions = EditorInfo.IME_ACTION_DONE
            textSize = 20f
            setTextColor(-1)
            setOnEditorActionListener { _, _, _ -> seen.text = "$name=$text"; true }
        }, LinearLayout.LayoutParams(-1, 220))
        // Tách hai màn hình vì Android 15 che đen cả cửa sổ có ô mật khẩu khi đang chiếu.
        if (intent.getBooleanExtra("mat", false)) box("mật khẩu", InputType.TYPE_TEXT_VARIATION_PASSWORD) else box("thường", 0)
        setContentView(page)
    }
}
