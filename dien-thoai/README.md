# Điện thoại lên máy tính

Chiếu màn hình điện thoại Android lên máy Windows và gửi tệp qua lại. Hai app: `DienThoaiLenMay.exe` cho máy tính, `DienThoaiLenMay.apk` cho điện thoại (Android 10 trở lên).

## Cách nối

- Bluetooth dùng để ghép nối lần đầu và truyền được cả hình lẫn tệp khi không có mạng. Hình khi đó cao tối đa 480 (cạnh ngắn), 15 hình/giây.
- Hai máy chung một Wi-Fi (hoặc máy tính vào điểm phát sóng của điện thoại) thì app tự chuyển hình và tệp sang Wi-Fi, không cần làm gì thêm.
- Máy tính là bên gọi sang điện thoại qua Wi-Fi, nên không phải mở tường lửa Windows.

## An toàn

- Bluetooth bắt buộc đã ghép đôi. Lần đầu máy tính hỏi có cho phép hay không, rồi trao một khóa riêng cho điện thoại.
- Dữ liệu qua Wi-Fi mã hóa AES-256-GCM bằng khóa đó.
- Bấm **Quên** ở một trong hai bên thì khóa bị xóa ở bên đó. Quên từ máy tính sẽ ngắt điện thoại ngay.

## Mã nguồn

| Chỗ | Việc |
|---|---|
| `pc/src/link.rs`, `android/.../Wire.kt` | Giao thức và mã hóa, hai bên có chung một mẫu số để thử |
| `pc/src/core.rs` | Thiết bị, chuyển tệp, chọn đường truyền |
| `pc/src/win.rs` | Nghe Bluetooth, khay, mở cửa sổ |
| `pc/src/trang.html`, `web.rs` | Giao diện, chạy trong cửa sổ Edge, chỉ mở trên chính máy này |
| `android/.../LinkService.kt` | Giữ kết nối khi app thu nhỏ |
| `android/.../Caster.kt` | Chụp, nén H.264, tự hạ chất lượng khi đường truyền chậm |
| `thu-hai-dau/chay.js` | Bài thử bấm cả hai app thật trên máy ảo Android |

## Dựng

- Máy tính: `cargo build --release` trong `pc`.
- Android: `./gradlew assembleRelease` trong `android`, đặt `KHOA_KY` và `KHOA_KY_MAT_KHAU` để ký. Bản sau phải ký cùng khóa thì điện thoại mới cho cài đè.

Bản debug của app Android có thêm mục "Máy tính thử", nối qua TCP thay cho Bluetooth để chạy trên máy ảo.
