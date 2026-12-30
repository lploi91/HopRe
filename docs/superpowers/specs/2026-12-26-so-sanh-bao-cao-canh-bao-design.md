# So sánh đồ thị, xuất hình và cảnh báo: thiết kế

Ngày 2026-12-26. Đã được duyệt trong hội thoại cùng ngày, nơi nhận cảnh báo là Zalo kèm Telegram. Bổ sung cho [thiết kế bản đầu](2026-12-26-hopre-design.md).

## Mục đích

Theo dõi nhiều đường mạng mà không phải canh màn hình: nhìn một chỗ thấy các đường chậm cùng lúc hay không, được báo khi có sự cố, và có hình làm bằng chứng khi làm việc với nhà mạng.

## Có trong đợt này

- Trang so sánh 2, 3, 4 hoặc 5 đồ thị cùng lúc.
- Trên mỗi đồ thị: ẩn hoặc hiện các vạch đổi đường, và đổi hop đang vẽ.
- Xem và xuất hình đồ thị theo giờ, ngày, tháng hoặc khoảng tự chọn.
- Cảnh báo theo ping (ICMP), cổng TCP và cổng UDP.
- Gửi cảnh báo và lúc trạng thái trở lại bình thường: thông báo trên màn hình, Zalo, Telegram.
- Cho cả Ubuntu và Windows.

## Không có trong đợt này

E-mail, cảnh báo khi đã đóng chương trình, đo từng hop bằng TCP/UDP (Windows đòi quyền quản trị), đồ thị riêng cho cổng, tự gửi báo cáo theo lịch, giờ yên lặng.

## Các cách đã cân nhắc

| Việc | Đã chọn | Không chọn, vì sao |
|---|---|---|
| Lưu cho hình theo tháng | Bản tóm tắt từng phút, 13 tháng, khoảng 6 MB mỗi đích mỗi tháng (đo thử với đường 13 hop) | Giữ hết số đo chi tiết: 130 MB mỗi đích mỗi tháng. Tóm tắt 5 phút: chỉ 1,2 MB, nhưng hình một giờ của tuần trước chỉ còn 12 điểm |
| Dựng hình | Vẽ lại bằng đúng mã đồ thị của cửa sổ, ngoài màn hình, trên card đồ hoạ cửa sổ đang dùng | Chụp cửa sổ: hình phụ thuộc cỡ cửa sổ và nền tối. Thư viện vẽ riêng: phải viết đồ thị hai lần |
| Kênh gửi tin | Zalo và Telegram, cách gọi gần như giống nhau | Chỉ Telegram: đã bị yêu cầu chặn ở Việt Nam. E-mail: phải làm riêng phần cấu hình máy chủ thư |
| Thông báo trên Windows | Thông báo của biểu tượng ở khay hệ thống, chạy từ Windows cũ tới mới và thử được bằng Wine | Toast của WinRT: phải ghi vào registry, và không thử được ở đây |

## Dữ liệu

- Số đo chi tiết vẫn giữ 7 ngày. Mỗi giờ, và lúc mở chương trình, các phút đã qua được tóm tắt: mỗi hop và riêng đích có số gói gửi, mất, độ trễ thấp nhất, trung bình, cao nhất và độ dao động.
- Bản tóm tắt được suy ra từ số đo chi tiết, nên tắt ngang giữa chừng cũng không mất, và lần đầu mở bản mới thì 7 ngày cũ cũng có tóm tắt.
- Khoảng xem có mỗi đoạn vẽ dài từ một phút trở lên thì đọc bản tóm tắt; khoảng ngắn hơn đọc số đo chi tiết, hết số đo chi tiết thì mới dùng tóm tắt.
- Mọi lần mất kết nối đều được ghi vào nhật ký, kể cả khi không bật báo, vì báo cáo cần tới. Lần đầu mở bản mới, 7 ngày cũ cũng được dò lại.

## Trang so sánh

- Cột bên trái có thêm hai mục ở trên cùng: *So sánh đồ thị* và *Cảnh báo*. Bấm vào một đích thì về trang của đích đó.
- Chọn số đồ thị 2, 3, 4 hoặc 5. Mỗi đồ thị chọn đích và hop. Lần đầu mở thì lấy các đích theo thứ tự trong danh sách.
- Các đồ thị xếp chồng, chung trục giờ và chung thang ms. Rê chuột thì thấy số đo của mọi đồ thị ở cùng một lúc.
- Đích, hop, số đồ thị, độ dài khoảng xem và việc ẩn vạch đều được nhớ cho lần mở sau.
- Bấm vào vạch đổi đường thì mở đích đó, với lần đổi ấy đã được so sánh.

## Khoảng thời gian

Thêm *30 ngày* và *Tuỳ chọn* (từ lúc nào tới lúc nào) vào hàng 10 phút, 1 giờ, 6 giờ, 24 giờ, 7 ngày; dùng chung cho trang của đích và trang so sánh.

## Xuất hình

- Nút *Xuất hình* có ở cả hai trang. Các đồ thị trong hình là các đồ thị đang mở.
- Chọn giờ, ngày, tháng theo lịch (lùi, tiến từng bước) hoặc khoảng tự chọn. Thấy trước đúng hình sẽ lưu.
- Hình PNG nền trắng, nét gấp đôi, gồm: tên, địa chỉ, khoảng thời gian; các đồ thị; với mỗi đồ thị là độ trễ thấp nhất, trung bình, cao nhất và tỉ lệ mất gói; số lần và tổng thời gian mất kết nối; danh sách mất kết nối và đổi đường; chú giải màu.
- Lưu vào thư mục `HopRe` trong thư mục ảnh của người dùng, không ghi đè hình cũ. Có nút mở thư mục.

## Cảnh báo

| Điều kiện | Bắt đầu báo | Hết |
|---|---|---|
| Mất kết nối (ping) | Đích từng trả lời nay im 3 lần đo liền | Trả lời lại một lần |
| Cổng TCP | 3 lần liền không nối được; nói rõ là máy từ chối hay không trả lời | Nối được một lần |
| Cổng UDP | 3 lần liền bị từ chối, hoặc cổng từng trả lời nay im 3 lần liền | Trả lời một lần, hoặc thôi bị từ chối 3 lần liền |
| Độ trễ | Trung bình một phút gần nhất vượt mức (ít nhất 10 lần đo) | Xuống dưới 90% của mức |
| Mất gói | Tỉ lệ trong 5 phút gần nhất vượt mức (ít nhất 20 lần đo), không tính những lúc mất kết nối | Xuống dưới 90% của mức |
| Đổi đường | Khi chương trình ghi nhận một lần đổi | Không có |

- Cổng được thử 10 giây một lần; đang nghi hỏng thì 2,5 giây một lần cho tới khi chắc chắn.
- Cổng UDP im lặng mà chưa từng trả lời thì hiện *không rõ*, không báo hỏng. Cổng 53, 123, 3478 được hỏi đúng câu của DNS, NTP, STUN để có câu trả lời.
- Mặc định bật *mất kết nối* và *đổi đường*; độ trễ và mất gói phải tự bật.
- Tạm dừng một đích thì cũng ngừng thử cổng của nó.

## Gửi tin

- Đợi 4 giây sau sự việc đầu tiên rồi mới gửi, để nhiều đích hỏng cùng lúc chỉ thành một tin.
- Một tin lúc bắt đầu, một tin lúc hết kèm thời gian kéo dài. Hết trước khi kịp gửi thì gộp làm một.
- Chập chờn liên tục thì khoảng cách giữa hai tin Zalo hoặc Telegram tăng dần từ 30 giây lên 15 phút, tin sau gộp mọi việc từ tin trước. Lý do: Zalo tính hạn mức tin mỗi tháng.
- Không gửi được vì mất mạng thì thử lại cho tới khi được, kể cả sau khi mở lại chương trình, trong vòng 24 giờ. Tin luôn ghi giờ xảy ra sự việc.
- Mã bot sai, người nhận đã chặn bot hay hết hạn mức thì hiện ngay trên trang *Cảnh báo*.
- Nối bot: dán mã bot, nhắn một tin cho bot, chương trình hiện tên người vừa nhắn và hỏi lại trước khi nhận. Lý do phải hỏi: ai biết tên bot cũng nhắn cho nó được.
- Tin chỉ chứa tên hoặc địa chỉ đích, sự việc và giờ. Không gửi tên máy hay tên người dùng.

## Riêng tư

Mã bot và người nhận nằm trong tệp riêng trong thư mục dữ liệu, dạng chữ thường, trên Linux chỉ chủ máy đọc được. Tệp lịch sử đo không chứa mã bot, nên gửi cho người khác xem vẫn an toàn.

## Kiểm chứng

- Quy tắc cảnh báo, gộp tin, đọc tóm tắt, khoảng thời gian: kiểm thử bằng thời gian giả.
- Cổng TCP và UDP: máy chủ thật trên máy này và trong mạng ảo.
- Zalo và Telegram: máy chủ giả trên máy này; máy chủ thật chỉ thử được với mã bot sai. Gửi tới người thật thì người dùng tự thử bằng nút *Gửi thử*.
- Hình xuất ra và mọi trang: dựng ảnh ở nền sáng, nền tối, cửa sổ nhỏ rồi xem bằng mắt.
- Bản Windows: Wine.

## Để người viết quyết định

Bố cục chi tiết, câu chữ, cấu trúc mã nguồn, định dạng lưu.
