# Cast màn hình

Đưa màn hình, tiếng máy và micro của một máy Windows sang máy khác trong cùng mạng. Máy thu không cần cài gì, chỉ cần Chrome hoặc Edge (Firefox chưa thử).

![Cửa sổ app](anh/app.png)

## App cast: cách dùng

1. **Máy phát:** mở `CastManHinh.exe`. Lần đầu Windows hỏi tường lửa thì chọn cho phép ở mạng **Private**. File chưa có chữ ký số nên có thể hiện cảnh báo SmartScreen: chọn "More info" rồi "Run anyway".
2. **Máy thu:** mở trình duyệt, vào địa chỉ đang hiện trên app (ví dụ `192.168.1.20:8720`), nhập mã 6 số rồi bấm **Xem**.

Máy cắm dây và máy Wi-Fi vẫn thấy nhau nếu chung một bộ phát. Lần sau trang tự nhớ mã. Bấm **Cửa sổ nổi** để hình thu nhỏ nằm trên các cửa sổ khác.

Bấm X thì app ẩn xuống khay và vẫn cast được. Muốn thoát hẳn: chuột phải biểu tượng ở khay, chọn **Thoát**.

## App livestream: phát lên YouTube, Facebook, Twitch

`LivestreamManHinh.exe` là app riêng, dùng chung phần chụp và nén với app cast. Hai app không ảnh hưởng nhau.

![Cửa sổ app livestream](anh/livestream.png)

1. Chọn nền tảng, bấm **Mở trang …**, chép **khóa stream** (stream key) ở đó.
2. Quay lại app, bấm **Dán khóa**. App không hiện khóa ra màn hình, và lưu khóa đã mã hóa bằng tài khoản Windows của bạn.
3. Bấm **Bắt đầu phát**. Tên buổi phát và ai được xem thì chỉnh trên trang của nền tảng.

| Chất lượng | Hình | Tốc độ gửi |
|---|---|---|
| Nhẹ (mặc định) | 1280×720, 30 hình/giây | 4 Mbps |
| Nét | 1920×1080, 30 hình/giây | 6 Mbps |
| Mượt | 1920×1080, 60 hình/giây | 9 Mbps, riêng Twitch 6 |

- Máy bạn chỉ gửi một luồng, dù bao nhiêu người xem.
- Micro mặc định **tắt**. Tiếng máy, micro và con trỏ đổi được ngay khi đang phát.
- Người xem thấy toàn bộ màn hình đã chọn, kể cả thông báo hiện lên.
- Rớt mạng thì app tự nối lại trong khoảng 5 phút. Mạng tải lên không kịp thì app bỏ bớt hình và báo.
- Luồng được mã hóa trên đường truyền (RTMPS).
- Đang phát mà bấm X thì app ẩn xuống khay và vẫn phát.

Tự kiểm tra mà không lên sóng: `LivestreamManHinh.exe --test 10` ghi `bao-cao-livestream.txt` và `thu-livestream.flv` (mở bằng VLC).

## Vì sao nhẹ cho máy phát

- Không có máy nào xem thì app không chụp, không nén, không mở micro.
- Hình được chụp, thu nhỏ và nén ngay trên GPU. Chỉ mảnh nét gốc mới được chép về RAM, mỗi lần tối đa 1024×128 điểm ảnh.
- Vài giây sau khi bắt đầu cast, app trả lại phần RAM chỉ dùng lúc khởi động.
- Màn hình đứng yên quá 1 giây thì chỉ gửi một phần ba số khung.
- Máy thu chậm thì chỉ máy đó bị bỏ hình.

| Chất lượng | Hình | Tối đa khoảng |
|---|---|---|
| Nhẹ (mặc định) | cao 720, 30 hình/giây | 3 Mbps mỗi máy |
| Nét | cao 1080, 30 hình/giây | 6 Mbps mỗi máy |
| Mượt | cao 1080, 60 hình/giây | 10 Mbps mỗi máy |

**Trần băng thông** giới hạn tổng lượng gửi cho mọi máy thu, để dành phần còn lại cho việc khác. Mạng nghẽn thì app tự hạ tốc độ rồi tăng dần lại khi mạng ổn. Dữ liệu cast chỉ đi trong mạng nhà, không tính vào đường Internet.

## Nét gốc khi đứng yên

Video H.264 luôn mất một ít chi tiết. Vì vậy phần màn hình nào đứng yên từ 0,6 giây sẽ được gửi thêm một lần dưới dạng PNG đúng độ phân giải gốc, và trang xem đặt nó đè lên video. Phần đang chuyển động vẫn xem bằng video. Chi tiết ở `src/tiles.rs`. Cửa sổ nổi chỉ hiện phần video.

## Nối thẳng hai máy bằng cáp LAN

Cắm một sợi cáp mạng giữa hai máy, chờ khoảng một phút, rồi trong app bấm nút tên mạng tới khi hiện **Cáp nối thẳng** và dùng địa chỉ đó. Windows thường xếp mạng này vào loại **Public**, nên tường lửa phải cho `CastManHinh.exe` qua ở cả mạng Public. Máy thu vẫn vào Internet bằng Wi-Fi như cũ.

## An toàn

App chỉ nhận kết nối từ mạng nội bộ, cần đúng mã, và khóa 30 giây sau 5 lần nhập sai. Dữ liệu **không được mã hóa**, nên chỉ dùng trong mạng bạn tin tưởng, không dùng ở Wi-Fi công cộng. Bấm **Đổi mã** để ngắt mọi máy đang xem.

## Khi không kết nối được

- Hai máy phải chung lớp mạng (thường giống ba số đầu của IP) và không ở Wi-Fi khách.
- Kiểm tra tường lửa đã cho `CastManHinh.exe` qua ở mạng Private.
- Đang bật VPN thì địa chỉ hiện trên app có thể sai. Tắt VPN hoặc xem IP bằng `ipconfig`.

## Chạy thử và đo

```
CastManHinh.exe --test 10
```

App tự cast cho chính nó 10 giây, ghi `bao-cao-thu.txt` (tên bộ nén, CPU, RAM, số khung) cùng `thu-hinh.mp4` và `thu-tieng.mp4` ở thư mục đang đứng. Nên thoát app trước khi thử.

## Tình trạng kiểm thử

- Đã thử: trang xem trên Chrome với luồng H.264/AAC mẫu, nối lại khi mất kết nối, mã kết nối, cửa sổ app trong Wine.
- `node thu/trang-xem.js target/release/CastManHinh` (Linux) so lớp nét gốc trên Chrome với hình gốc, từng điểm ảnh.
- Bản 0.1 đã chạy trên Windows với NVENC. **Bản 0.2 chưa thử trên Windows thật:** phần lấy mảnh nét gốc từ GPU, đổi tốc độ nén giữa chừng và mức RAM mới.
- App livestream: đã phát thử hình vẽ sẵn bằng RTMP và RTMPS tới máy chủ giả lập trên Windows của GitHub, nhận đủ khung. **Chưa thử:** phát thật lên YouTube, Facebook, Twitch, và chụp màn hình ở app này.

## Mã nguồn

| File | Việc |
|---|---|
| `src/xem.html` | Trang xem trên máy thu |
| `src/server.rs`, `src/hub.rs` | Máy chủ, mã kết nối, hàng đợi cho từng máy thu |
| `src/mp4.rs` | Đóng gói H.264 và AAC cho trình duyệt |
| `src/tiles.rs`, `src/rate.rs` | Lớp nét gốc, chọn tốc độ nén |
| `src/win/caster.rs` | Vòng lặp chụp, nén, gửi |
| `src/win/encoder.rs`, `screen.rs`, `audio.rs` | Nén, lấy hình, thu tiếng |
| `src/view.rs`, `src/win/mod.rs` | Giao diện, cửa sổ, khay |
| `src/live/` | App livestream: RTMP, FLV, hàng đợi, giao diện |
| `src/win/live/` | App livestream: vòng lặp chụp và gửi, cửa sổ, khay |

Phần chụp màn hình, con trỏ và thu tiếng lấy từ [quay-man-hinh](https://github.com/HongTrung213/quay-man-hinh).

Dựng trên Windows: `cargo build --release`. Trên Linux, `cargo test` cần font Open Sans, còn `cargo run -- hinh.h264 tieng.aac 30 1280 720` phát một file mẫu để thử trang xem.
