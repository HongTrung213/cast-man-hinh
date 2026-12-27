package vn.castmanhinh.dienthoai

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.Toast

/** Không có giao diện: nhận tệp được chia sẻ, giao cho dịch vụ rồi đóng. */
class ShareActivity : Activity() {
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        @Suppress("DEPRECATION")
        val uris: List<Uri> = when (intent.action) {
            Intent.ACTION_SEND -> listOfNotNull(intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM))
            Intent.ACTION_SEND_MULTIPLE -> intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty().filterNotNull()
            else -> emptyList()
        }.filter { it.scheme == "content" } // file:// có thể trỏ vào dữ liệu riêng của app này
        val ready = LinkService.running?.pc != null || Store(this).pcs.any { it.key.isNotEmpty() }
        val say = when {
            uris.isEmpty() -> "Mục này không phải tệp nên chưa gửi được."
            !ready -> "Hãy mở app và kết nối với máy tính trước."
            else -> {
                LinkService.send(this, uris)
                if (uris.size == 1) "Đang gửi sang máy tính" else "Đang gửi ${uris.size} tệp sang máy tính"
            }
        }
        Toast.makeText(this, say, Toast.LENGTH_SHORT).show()
        finish()
    }
}
