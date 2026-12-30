# Tiếng Anh

Ngày 2026-12-30. Đã được duyệt trong hội thoại cùng ngày. Áp dụng cho cả bản có cửa sổ và [`hopre-cli`](2026-12-30-hopre-cli-design.md).

## Để làm gì

Người không đọc được tiếng Việt cũng dùng được HopRe, và gửi được báo cáo tiếng Anh cho nhà mạng nước ngoài.

## Các cách đã cân nhắc

| Cách | Được | Mất |
|---|---|---|
| **Một chương trình, đổi tiếng ở bên trong (đã chọn)** | Một tệp cho mọi người, đổi ngay, giữ lịch sử | Tệp lớn hơn một chút |
| Hai bản dựng riêng | Mỗi tệp chỉ một tiếng | Gấp đôi số tệp phải dựng và thử, đổi tiếng phải tải lại |
| Tệp dịch bên ngoài (gettext, fluent) | Dễ thêm tiếng thứ ba | Thêm thư viện, câu chữ nằm xa chỗ dùng nên dễ lệch nhau |

## Người dùng thấy gì

- Nút **Tiếng Việt / English** ở cuối cột bên trái. Đổi ngay, không phải mở lại, nhớ cho lần sau.
- `hopre-cli lang en|vi`, và `sudo ./install.sh --lang en`.
- Mặc định là tiếng Việt, không đoán theo hệ điều hành.
- Tin Zalo, Telegram, hình và báo cáo HTML theo tiếng đã chọn. Lúc xuất báo cáo chọn được tiếng khác.
- Tiếng Anh viết `30.7 ms`, `26 Dec 2026`. Tiếng Việt giữ nguyên `30,7 ms`, `26/12/2026`.
- Tên thư mục dữ liệu và các cột CSV không đổi.

## Cách làm

- `src/lang.rs`: hai câu nằm cạnh nhau ngay chỗ dùng, `tr!("Đóng", "Close")` và `trf!` cho câu có phần thay đổi. Trình biên dịch bắt lỗi khi thiếu một trong hai.
- Lựa chọn nằm trong tệp `lang` cạnh lịch sử, để lệnh đọc được cả khi dịch vụ chưa chạy.
- Lịch sử ghi sự việc bằng tiếng Việt như trước, dịch lúc hiện ra. Đổi tiếng thì cả sự việc cũ cũng đổi theo.
- Trình cài nhờ dịch vụ đổi tiếng, không dùng quyền root ghi vào thư mục của tài khoản `hopre`.
- Lệnh chưa biết người dùng đọc tiếng nào thì báo lỗi bằng cả hai.

## Dễ hỏng nhất

- Sót câu tiếng Việt: một test đi qua mọi trang bằng tiếng Anh và hỏng nếu còn chữ có dấu.
- Chữ Anh dài hơn làm vỡ bố cục: dựng ảnh mọi trang ở cửa sổ rộng và hẹp để xem bằng mắt.

## Chấp nhận

Một lời báo đang hiện lúc đổi tiếng, như lỗi thêm đích, giữ tiếng cũ cho tới khi có lời báo mới.
