# Trang Tổng quan và phần tác giả: thiết kế

Ngày 2026-12-27. Đã được duyệt trong hội thoại cùng ngày, dựa trên giao diện của NetMon (PingMon v5) do tác giả viết. Bổ sung cho [thiết kế đợt trước](2026-12-26-so-sanh-bao-cao-canh-bao-design.md).

## Mục đích

Nhìn một trang là biết đích nào đang có vấn đề và vấn đề nằm ở hop nào.

## Lấy từ NetMon

Thẻ cho từng đích, 1 tới 4 cột, bảng hop tô màu, đồ thị cột 10 phút, dấu tím ở hop đổi đường (hiện, ẩn, chỉ hop đã đổi), đặt lại dấu, danh sách lần đổi trong thẻ, tạm dừng từng đích, chế độ 2 dòng.

## Khác NetMon

| Việc | Ở đây | Vì sao |
|---|---|---|
| Hop giữa đường mất gói nhưng các hop sau tốt | Không tô màu | Router chỉ bớt trả lời ping. Tô đỏ thì báo nhầm là đường hỏng |
| Ngưỡng màu | Theo mức của từng đích ở trang Cảnh báo | Đích ở xa vốn đã chậm hơn, một ngưỡng chung không hợp |
| Tiếng kêu, cảnh báo jitter | Không có | Chưa được yêu cầu |
| Xoá đích trên thẻ | Không có | Trang của đích đã có, kèm câu hỏi lại |

## Quyết định

- Nhãn của thẻ là mức xấu nhất trong độ trễ và mất gói của đích. Vừa mất một gói thì xét theo trung bình, chưa gọi là Kém. Mất kết nối, không gửi được hoặc cổng đang canh bị hỏng là Kém. Chặn ping mà cổng vẫn mở là Tốt.
- Dấu đổi đường tính trong 24 giờ, theo cách căn hai đường của trang so sánh, nên hop chỉ bị đẩy lùi thì không có dấu.
- Đặt lại dấu chỉ đổi lúc bắt đầu đánh dấu, không xoá lịch sử.
- Số cột được nhớ riêng cho cách xem thường và chế độ 2 dòng. Cột không đủ chỗ (dưới 300 điểm) thì không chọn được.
- Tác giả hiện ở cuối cột bên trái, trong README và trong thông tin của tệp `.exe`.

## CSV và báo cáo HTML (thêm sau, theo yêu cầu cùng ngày)

- Nằm chung hộp thoại với xuất hình, nên chọn được giờ, ngày, tháng hoặc khoảng tự chọn. NetMon chỉ xuất phần đang có trong bộ nhớ.
- Sáu cột đầu của CSV giống NetMon, để công cụ đã viết cho tệp cũ vẫn đọc được. Dấu phẩy và chấm thập phân cũng theo NetMon.
- Mỗi đích một tệp CSV. Vượt số dòng Excel mở được thì chuyển sang mỗi phút một dòng.
- Trang HTML là một tệp, không lấy gì từ mạng. Tên máy trong DNS được mã hoá để không chạy thành mã.
- Kết luận chỉ nêu hop khi mất gói kéo dài liên tục từ đó tới đích và chạm mức cảnh báo của đích.
- Hình cũng dựng bằng CPU (từ 0.6.0), nên máy không có card đồ hoạ vẫn lưu được cả ba loại.

## Mã

`src/ui/grade.rs` chấm mức, `src/ui/card.rs` vẽ một thẻ, `src/ui/overview.rs` là trang. Trang chỉ đọc dữ liệu đã có trong bộ nhớ, không thêm gì vào cơ sở dữ liệu ngoài một dòng lựa chọn.
