# Điện thoại lên máy tính

Chiếu màn hình điện thoại Android lên máy Windows và gửi tệp qua lại. Hai app: `DienThoaiLenMay.exe` cho máy tính, `DienThoaiLenMay.apk` cho điện thoại (Android 10 trở lên).

## Cách nối

- Bluetooth dùng để ghép nối lần đầu và truyền được cả hình lẫn tệp khi không có mạng. Hình khi đó cao tối đa 480 (cạnh ngắn), 15 hình/giây.
- Hai máy chung một Wi-Fi (hoặc máy tính vào điểm phát sóng của điện thoại) thì app tự chuyển hình và tệp sang Wi-Fi, không cần làm gì thêm.
- Máy tính là bên gọi sang điện thoại qua Wi-Fi, nên không phải mở tường lửa Windows.

## Điều khiển

Trên điện thoại bấm **Bật quyền điều khiển** rồi bật "Điều khiển từ máy tính" trong phần Trợ năng. Sau đó, trên hình ở máy tính:

- Chuột trái là ngón tay: bấm, giữ, kéo. Con lăn để cuộn, giữ Shift để cuộn ngang.
- Chuột phải hoặc Esc là Quay lại, chuột giữa là Trang chủ.
- Bấm vào ô chữ rồi gõ bằng bàn phím máy tính, kể cả tiếng Việt và Ctrl+V. Android 10 đến 12 không gõ được ô mật khẩu.

Điện thoại chỉ nghe lệnh khi đang chiếu. App ngân hàng có thể không chạy khi quyền Trợ năng bật. Android 15 trở lên che đen màn hình có ô mật khẩu khi đang chiếu; vẫn gõ được, chỉ không nhìn thấy.

## Giao diện

Hai app dùng chung một bảng màu theo vai trò (xanh dương cho việc chính, xanh lá cho trạng thái đang nối, đỏ cho dừng và xóa) và tự theo nền sáng hoặc tối của máy. Khai báo ở `:root` trong `pc/src/trang.html` và `android/app/src/main/res/values*/colors.xml`; đổi một bên thì đổi cả bên kia. Icon lấy từ [Phosphor](https://phosphoricons.com) (giấy phép MIT, nguyên văn ở `GIAY-PHEP-PHOSPHOR.txt`).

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
| `android/.../ControlService.kt` | Chạm, vuốt, gõ chữ theo lệnh máy tính |
| `android/.../Caster.kt` | Chụp, nén H.264, tự hạ chất lượng khi đường truyền chậm hoặc bộ nén không kịp |
| `thu-hai-dau/chay.js` | Bài thử bấm cả hai app thật trên máy ảo Android |

## Dựng

- Máy tính: `cargo build --release` trong `pc`.
- Android: `./gradlew assembleRelease` trong `android`, đặt `KHOA_KY` và `KHOA_KY_MAT_KHAU` để ký. Bản sau phải ký cùng khóa thì điện thoại mới cho cài đè.

Bản debug của app Android có thêm mục "Máy tính thử", nối qua TCP thay cho Bluetooth để chạy trên máy ảo.
