# hopre-cli: bản không cần màn hình

Ngày 2026-12-30. Đã được duyệt trong hội thoại cùng ngày. Dùng lại phần đo, cảnh báo, gửi tin và báo cáo của [thiết kế bản đầu](2026-12-26-hopre-design.md).

## Để làm gì

Đặt HopRe lên máy chủ, VPS hoặc máy nhỏ không có màn hình, để nó đo suốt ngày đêm và báo qua Zalo, Telegram. Tắt SSH hay khởi động lại máy thì vẫn đo.

## Các cách đã cân nhắc

| Cách | Được | Mất |
|---|---|---|
| **Dịch vụ chạy nền và lệnh điều khiển (đã chọn)** | Đo liên tục, điều khiển qua SSH, viết được kịch bản | Phải cài dịch vụ một lần |
| Giao diện trong terminal như `mtr` | Làm nhanh | Đóng terminal là ngừng đo, ngừng cảnh báo |
| Trang web xem từ xa | Đẹp, xem được trên điện thoại | Phải có mật khẩu và mã hoá, mở thêm cổng ra ngoài |

## Người dùng thấy gì

- `hopre-cli run` đo cho tới khi bị dừng. Dịch vụ chạy đúng lệnh này.
- `add`, `remove`, `pause`, `resume`, `interval`, `list`: quản lý các đích.
- `show`, `watch`: bảng hop của một đích, một lần hoặc tự cập nhật. `changes`: đường cũ và mới đặt cạnh nhau. `events`: nhật ký.
- `alert`: ngưỡng và cổng cần canh. `bot`: nối Zalo, Telegram.
- `report`: HTML hoặc CSV, ghi vào thư mục đang đứng.

Lời báo và số liệu giống hệt bản có cửa sổ. Không có hình PNG và thông báo trên màn hình.

## Cách làm

- Hai tính năng của Cargo: `gui` (mặc định) và `cli`. Lõi không phụ thuộc thư viện đồ hoạ nào.
- Chỉ dịch vụ mở cơ sở dữ liệu và giữ mã bot. Lệnh nói chuyện với nó qua một socket Unix: gửi nguyên các tham số, nhận lại chữ đã soạn sẵn. Không mở cổng mạng nào.
- Quyền dùng là quyền của socket: root và nhóm `hopre`. Dịch vụ chạy bằng người dùng `hopre`, không phải root.
- Mã bot chỉ được đọc từ bàn phím, không bao giờ là tham số, vì tham số lộ ra trong `ps` và lịch sử lệnh.
- Dữ liệu tách khỏi bản có cửa sổ: `/var/lib/hopre` khi là dịch vụ, `~/.local/share/hopre-cli` khi tự chạy tay.
- Liên kết tĩnh với musl, cho x86-64 và ARM 64-bit. Một tệp chạy trên mọi bản phân phối, không phụ thuộc phiên bản glibc.
- Kịch bản cài viết bằng sh thuần, vì Alpine không có bash. Tạo dịch vụ cho systemd hoặc OpenRC. Nhóm của dịch vụ chưa được gửi ping thì nới `net.ipv4.ping_group_range`.

## Dễ hỏng nhất

- Dịch vụ chưa chạy, hoặc người dùng chưa có quyền: lệnh phải nói rõ cách sửa.
- Một tên máy được đo qua cả IPv4 lẫn IPv6: phải hỏi lại chứ không chọn bừa.
- Bản phân phối cũ: systemd 219 của CentOS 7 không hiểu các thiết lập mới.
- Đầu ra nối vào ống hoặc tệp: không được có mã màu.
- Dịch vụ bị dừng: phải ghi nốt số đo trong bộ nhớ.
