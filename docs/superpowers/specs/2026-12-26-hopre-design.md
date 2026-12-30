# HopRe: thiết kế bản đầu

Ngày 2026-12-26. Đã được duyệt trong hội thoại cùng ngày. Phần *Bản Windows* được thêm sau, cũng trong ngày đó.

## Mục đích

Tìm ra hop nào gây chậm hoặc mất gói trên đường tới một hay nhiều đích, và biết sự cố có trùng với lúc nhà mạng đổi đường hay không. Khi đường tracert thay đổi, người dùng đặt được đường cũ cạnh đường mới để so sánh.

## Có trong bản đầu

- Ứng dụng cửa sổ trên Ubuntu, viết bằng Rust, mở lên là dùng, không cần sudo.
- Theo dõi nhiều đích song song; mỗi vòng đo tất cả các hop cùng lúc.
- Phát hiện, lưu và đánh dấu các lần đổi đường.
- So sánh đường đi trước và sau một lần đổi, hoặc giữa hai thời điểm bất kỳ.
- Lịch sử lưu ngay trên máy.

## Chưa có trong bản đầu

Windows (đã thêm sau, xem *Bản Windows*), cảnh báo và xuất hình (đã thêm sau, xem [thiết kế riêng](2026-12-26-so-sanh-bao-cao-canh-bao-design.md)), IPv6 (đã thêm sau, xem [thiết kế riêng](2026-12-27-ipv6-design.md)), tiếp tục đo khi đã đóng cửa sổ.

## Các cách đã cân nhắc

| Cách | Được | Mất |
|---|---|---|
| **Ứng dụng cửa sổ (đã chọn)** | Giống PingPlotter nhất, một tệp chạy, không cần máy chủ | Chỉ ghi dữ liệu khi đang mở |
| Dịch vụ chạy nền, xem bằng trình duyệt | Ghi 24/7, nhiều người cùng xem | Cần một máy luôn bật, phải làm đăng nhập |

## Điều đã đo được trên máy này

Các điểm dưới đây là ràng buộc cho phần gửi và nhận gói tin.

1. Socket ICMP không đặc quyền (`SOCK_DGRAM`) cùng `IP_RECVERR` là đủ để traceroute. TTL đặt riêng cho từng gói.
2. Kernel từ chối lệnh gửi khi socket còn một lỗi ICMP chưa đọc (6/6 lần ở hop 2 trong phép thử). Phải nhận ra và gửi lại, nếu không sẽ báo mất gói giả.
3. Phải dùng mốc thời gian nhận của kernel (`SO_TIMESTAMPNS`). Đọc phản hồi muộn từng cho ra 100 ms ở một hop thật ra chỉ 1 ms.
4. Có hop gần như luôn im lặng nhưng thỉnh thoảng lại trả lời (hop 7 trên đường tới 1.1.1.1).
5. Chưa gặp chia tải trên 4 đích đã thử, nên phần xử lý chia tải phải được kiểm chứng bằng mạng giả lập.

## Cách hoạt động

### Đo

- Mỗi đích có socket và luồng đo riêng. Mỗi vòng gửi một gói cho từng hop, từ hop 1 tới đích.
- Mặc định 2,5 giây một vòng, chỉnh được cho từng đích.
- Mọi gói tới cùng một đích giữ nguyên ICMP id và checksum, để router chia tải theo luồng luôn đưa chúng đi cùng một đường.
- Việc đo và ghi dữ liệu không phụ thuộc vào việc cửa sổ có đang hiển thị hay không.

### Phát hiện đổi đường

- Chỉ báo khi đường mới giữ nguyên trong 3 vòng liên tiếp có trả lời.
- Nếu chưa hop nào trong số các hop thay đổi từng trả lời đủ 10 vòng bằng đúng một địa chỉ thì phải đợi 10 vòng, vì chưa loại trừ được chia tải.
- Hop im lặng không phải là bằng chứng đổi đường. Hop chưa biết mà trả lời thì chỉ được điền thêm vào đường hiện tại.
- Địa chỉ mới xuất hiện rồi địa chỉ cũ quay lại ngay thì coi là hop có nhiều địa chỉ (chia tải): chỉ ghi chú, không báo.
- Nhiều hop đổi cùng lúc được gộp thành một lần đổi đường.
- Router báo "không tới được đích" là tình trạng của đích, không phải là đổi đường.

### So sánh

- Hai đường được căn theo địa chỉ chứ không theo số thứ tự, để khi chen thêm một hop thì các hop phía sau vẫn được nhận ra là giống nhau.
- Mỗi hàng cho biết: giống, khác, thêm, bớt, hoặc không rõ (một bên im lặng), kèm độ trễ và mất gói ở hai phía.

### Màn hình

- Bên trái: danh sách đích, trạng thái, độ trễ hiện tại, số lần đổi đường.
- Giữa: bảng hop với mất gói, độ trễ và thanh so sánh trực quan.
- Dưới bảng: đồ thị theo thời gian, có vạch đánh dấu lúc đổi đường.
- Dưới cùng: danh sách các lần đổi đường và bảng so sánh.
- Toàn bộ chữ trên giao diện là tiếng Việt.

### Lưu trữ

- SQLite tại `~/.local/share/hopre/history.db`.
- Số đo chi tiết giữ 7 ngày. Các lần đổi đường giữ lâu dài.

## Bản Windows

Một tệp `.exe` cho Windows 10 và 11 bản 64 bit, mở là chạy, không cài đặt, không cần quyền quản trị. Bản Ubuntu giữ nguyên. Từ 0.6.1 có thêm một tệp 32 bit chạy được từ Windows 7 tới Windows 11.

Giao diện, lịch đo, phát hiện đổi đường và lưu trữ dùng chung mã. Chỉ phần gửi và nhận gói tin viết riêng, bằng hàm gửi ping của Windows (`IcmpSendEcho2`), vì socket thô đòi quyền quản trị. Tệp được dựng trên Ubuntu bằng mingw-w64 nên không cần máy Windows. Dữ liệu nằm ở `%LOCALAPPDATA%\hopre`.

Khác bản Ubuntu ở những điểm sau:

- Windows tự chọn ICMP id và số thứ tự nên không giữ được checksum cố định. Ở nơi nhà mạng chia tải theo luồng, các gói vẫn đi nhiều nhánh. Khi mô phỏng, quy tắc 3 vòng báo nhầm đổi đường trong 25–31% số lần chạy, nên có thêm quy tắc 10 vòng ở trên; sau đó còn 0–0,4%.
- Windows chỉ báo độ trễ theo mili giây chẵn, nên độ trễ lấy theo đồng hồ của chương trình. Số của Windows cộng 16 ms là mức trần, để chương trình bị đánh thức muộn không bị hiểu thành mạng chậm.
- Lời báo "không tới được" do chính máy này gửi được nhận ra bằng bảng địa chỉ của máy. Mở thử cổng như trên Linux sẽ làm tường lửa của Windows hỏi người dùng.
- Windows không huỷ các gói đang bay khi dừng đo, nên luồng đo của một đích sống thêm tối đa 4 giây để nhận hết chúng. Giao diện không phải đợi.
- Màn hình không đủ chỗ cho cửa sổ 1280×860 thì mở phóng to, đủ chỗ thì mở ở giữa. GNOME tự lo việc này, Windows thì không.
- Ubuntu vẽ qua Vulkan, không có thì OpenGL. Windows vẽ bằng CPU và đưa lên bằng GDI (từ 0.6.0): trình điều khiển đồ họa cũ hoặc hỏng làm chương trình không hiện ra mà không báo gì.

Đã thử bằng Wine 10 trên Ubuntu: toàn bộ kiểm thử của phần lõi, mạng ảo có đổi đường thật, và cửa sổ. Chưa thử trên máy Windows thật, và Direct3D 12 không chạy được trong Wine này. Trong Wine, cửa sổ để yên tốn 60% một nhân; cửa sổ trống của thư viện winit cũng vậy, nên không phải do chương trình.

## Những điểm tự chọn khi viết, có thể đổi

- Gói quá 2 giây không có trả lời thì tính là mất. Tối đa 30 hop. Các gói trong một vòng cách nhau 4 ms.
- Địa chỉ đã biết là chia tải cần 30 vòng liên tiếp mới bị coi là đổi đường, để tránh trùng hợp ngẫu nhiên. Địa chỉ phụ không thấy lại trong 200 vòng thì bị quên đi.
- Đồ thị thời gian xem được nhiều hop cùng lúc, mỗi hop một dải, chung trục thời gian và chung thang ms.
- Bảng hop có thêm tên máy (DNS ngược) như PingPlotter.
- Số liệu trong bảng hop tính theo khoảng thời gian đang xem, kể từ lần đổi đường gần nhất.
- Khi mở lại ứng dụng, đường đi được so với lần chạy trước, nên lần đổi xảy ra lúc ứng dụng đóng vẫn được phát hiện.
- Giao diện dùng egui, dữ liệu dùng SQLite nhúng sẵn, không cần cài thêm gì trên máy.

Thêm trong lúc viết và chạy thử:

- Gói dừng đúng ở đích bị mất thì đích trông như ở xa hơn một hop. Phải thấy như vậy 5 vòng liền mới tin, nếu không sẽ vừa sai đường vừa giấu mất lần mất gói.
- Router đầu tiên chết thì chính máy này tự báo "không tới được". Lời báo đó không phải là trả lời của hop nào, nên được tính là mất gói.
- Hop đã biết mà im lặng thì tính là mất gói, kể cả khi đích chặn ping hoặc đã chết từ trước lúc mở chương trình.
- Phần mất gói kéo dài tới tận đích có màu đỏ; phần chỉ riêng một router lười trả lời có màu xám.
- Vài lần trễ vọt lên thì vượt ra ngoài thang đồ thị, còn hơn làm phần còn lại bẹp xuống đáy.
- Mở một đích ra là lần đổi đường gần nhất đã được so sánh sẵn.
- Mỗi màu một nghĩa: xanh là độ trễ, hổ phách và hình thoi là đổi đường, đỏ là mất gói. Tình trạng của đích còn khác nhau về hình, để không phải chỉ dựa vào màu.
- Nền sáng hay tối theo cài đặt của GNOME lúc mở chương trình, hoặc theo cài đặt của Windows.
- Bỏ các tên máy vô nghĩa mà nhà mạng đặt cho router, như `localhost`. Chưa hỏi được tên vì mất mạng thì 30 giây sau hỏi lại.
- Mở lần thứ hai thì hiện một cửa sổ nhỏ bảo dùng cửa sổ đang mở, vì hai chương trình cùng ghi sẽ làm số đo bị đôi.
- Vẽ qua Vulkan thay vì OpenGL. Trong phiên GNOME Remote Desktop, OpenGL của NVIDIA không chạy nên CPU phải vẽ hết: để yên đã tốn 29% một nhân, còn Vulkan tốn 3%.
- Trên Wayland, khung hình được gửi đi mà không chờ thêm ở card đồ hoạ. Nếu chờ, GNOME 50 giữ khung cuối lại và cửa sổ đứng hình cho tới khi có việc khác làm màn hình vẽ.

## Để người viết quyết định

Bố cục chi tiết, màu sắc, cấu trúc mã nguồn, định dạng lưu số đo.
