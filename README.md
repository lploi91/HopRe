# HopRe

Tiếng Việt | [English](README.en.md)

Theo dõi traceroute tới nhiều đích cùng lúc, trên Ubuntu và Windows. Khi nhà mạng đổi đường, đường cũ và đường mới được đặt cạnh nhau, kèm độ trễ và mất gói trước và sau lúc đổi.

Có sự cố thì chương trình báo lên màn hình, Zalo hoặc Telegram. Đồ thị của một giờ, một ngày hay cả tháng xuất được thành hình để gửi cho nhà mạng.

Máy chủ Linux không có màn hình thì dùng [`hopre-cli`](#chạy-trên-máy-chủ-linux), chạy nền và điều khiển bằng dòng lệnh.

Trước bản 0.7.0, chương trình mang tên khác. HopRe tự dọn lịch sử đo và cài đặt của bản cũ sang trong lần mở đầu tiên. Hãy đóng bản cũ trước, và từ đó đừng mở lại nó, vì nó sẽ bắt đầu một lịch sử trống.

![Màn hình chính](docs/man-hinh.png)

## Đổi sang tiếng Anh

Lúc đầu HopRe nói tiếng Việt. Đổi lúc nào cũng được, lịch sử vẫn giữ nguyên và lựa chọn được nhớ cho lần sau.

- **Bản có màn hình:** bấm **English** ở cuối cột bên trái, đổi ngay tức thì.
- **Trên máy chủ:** cài bằng `sudo ./install.sh --lang en`, hoặc gõ `hopre-cli lang en` lúc nào cũng được.

Tin gửi qua Zalo và Telegram, báo cáo HTML và hình xuất ra đều theo tiếng đã chọn. Muốn riêng một báo cáo bằng tiếng khác thì chọn ở **Tiếng của báo cáo** trong cửa sổ xuất, hoặc thêm `--lang en` vào `hopre-cli report`.

## Chạy trên Windows

Chép một trong hai tệp sang máy rồi mở. Không phải cài đặt, không cần quyền quản trị.

| Máy | Tệp |
|---|---|
| Windows 10, 11 bản 64 bit | `HopRe.exe` |
| Windows 7, 8, 8.1, hoặc Windows bản 32 bit | `HopRe-Win7-32bit.exe` |

Không rõ máy thuộc loại nào thì dùng tệp thứ hai, vì nó chạy được từ Windows 7 tới Windows 11. Hai tệp có tính năng như nhau và dùng chung lịch sử đo, chỉ khác là tệp thứ hai không hỗ trợ phần mềm đọc màn hình cho người khiếm thị.

Tệp chưa có chữ ký số nên lần đầu Windows có thể hiện bảng *Windows protected your PC*. Bấm **More info**, rồi **Run anyway**.

Nên để tệp trong một thư mục riêng, đừng mở ngay trong *Downloads*. Windows nạp cả những tệp `.dll` nằm cạnh chương trình, mà *Downloads* là nơi dễ lẫn tệp lạ.

Chương trình tự vẽ bằng CPU nên không cần card đồ họa hay trình điều khiển nào, chạy được cả trên máy cũ, máy ảo và máy điều khiển từ xa.

Nếu máy nào vẫn không mở được:

- Thử tệp `HopRe-Win7-32bit.exe`.
- Bấm phải vào tệp, chọn **Properties**. Nếu có ô **Unblock** thì đánh dấu rồi bấm **OK**.
- Xem phần mềm diệt virus có chặn hoặc cách ly tệp không.
- Trong Task Manager, tắt `HopRe` nếu còn một cửa sổ đang chạy ẩn. Bản cũ có tên `PingPlotter Advanced`.
- Gửi tệp `%LOCALAPPDATA%\hopre\khoi-dong.txt` cho tác giả. Tệp này ghi phiên bản Windows, từng bước lúc mở và lỗi nếu có. Không có tệp này nghĩa là Windows chưa cho chương trình chạy.

Gửi chương trình cho người khác thì gửi kèm `GIAY-PHEP.txt`, vì các thư viện bên trong đòi như vậy.

Hai tệp `.exe` được dựng ngay trên Ubuntu, cần Rust như bản Ubuntu ở dưới và thêm hai gói:

```bash
sudo apt install gcc-mingw-w64-x86-64 gcc-mingw-w64-i686
scripts/build-windows.sh         # kết quả: dist/HopRe.exe
scripts/build-windows7.sh        # kết quả: dist/HopRe-Win7-32bit.exe
```

## Chạy trên Ubuntu

Cần Rust 1.95 trở lên (cài ở [rustup.rs](https://rustup.rs)) và gói `build-essential`.

```bash
cargo run --release
```

Lần đầu biên dịch mất vài phút. Chương trình không cần sudo. Màn hình nền dùng X11 thì cần thêm gói `libxkbcommon-x11-0`.

Muốn mở từ menu ứng dụng thì chạy `scripts/install.sh`. Kịch bản này chỉ chép ba tệp vào `~/.local`; gỡ bằng `scripts/install.sh --remove`.

## Chạy trên máy chủ Linux

`hopre-cli` đo suốt ngày đêm như một dịch vụ, không cần màn hình. Đóng SSH hay khởi động lại máy thì nó vẫn chạy tiếp. Tệp chạy không cần thêm thư viện nào nên dùng được trên hầu hết các bản Linux, kể cả bản cũ như CentOS 7 và Ubuntu 16.04.

| `uname -m` hiện | Gói |
|---|---|
| `x86_64` | `hopre-cli-0.9.0-linux-x86_64.tar.gz` |
| `aarch64` | `hopre-cli-0.9.0-linux-aarch64.tar.gz` |

```bash
tar xzf hopre-cli-0.9.0-linux-x86_64.tar.gz
cd hopre-cli-0.9.0-linux-x86_64
sudo ./install.sh
```

Đăng xuất rồi đăng nhập lại, từ đó gõ lệnh không cần `sudo`. Tài khoản khác muốn dùng thì thêm vào nhóm `hopre`: `sudo usermod -aG hopre TÊN`.

```bash
hopre-cli add vnexpress.net 1.1.1.1     # theo dõi thêm; -6 để đo qua IPv6
hopre-cli list                          # mọi đích
hopre-cli watch vnexpress.net           # bảng hop, tự cập nhật mỗi giây
hopre-cli changes vnexpress.net         # đường cũ và đường mới cạnh nhau
hopre-cli alert vnexpress.net slow 100  # báo khi độ trễ quá 100 ms
hopre-cli alert vnexpress.net tcp:443   # canh một cổng
hopre-cli bot link zalo                 # gửi cảnh báo qua Zalo, hoặc telegram
hopre-cli report --day --ago 1          # báo cáo HTML của hôm qua; thêm --csv để lấy bảng số
hopre-cli lang en                       # đổi sang tiếng Anh; lang vi để đổi lại
hopre-cli help                          # mọi lệnh
```

- Quy tắc cảnh báo, cách nhận ra đổi đường và nội dung báo cáo giống hệt bản có màn hình. Bản này không xuất hình PNG và không hiện thông báo trên màn hình.
- Báo cáo được lưu vào thư mục đang đứng, thuộc về người gõ lệnh.
- Dịch vụ chạy bằng tài khoản riêng `hopre`, không phải root. Nếu hệ điều hành chưa cho tài khoản đó gửi ping, trình cài thêm nhóm `hopre` vào `net.ipv4.ping_group_range`, ghi ở `/etc/sysctl.d/60-hopre.conf`.
- Lịch sử và mã bot nằm ở `/var/lib/hopre`. Không dùng chung với bản có màn hình.
- Nâng cấp: giải nén gói mới rồi chạy lại `sudo ./install.sh`, tiếng đã chọn vẫn giữ nguyên. Gỡ: `sudo ./install.sh --remove`, lịch sử vẫn được giữ lại.
- Dịch vụ không chạy thì xem lý do bằng `sudo journalctl -u hopre`, trên Alpine là `sudo cat /var/log/hopre.log`.
- Không cài cũng chạy được: `./hopre-cli run` ở một terminal, gõ lệnh ở terminal khác. Dữ liệu khi đó ở `~/.local/share/hopre-cli`.
- Gửi cảnh báo cần gói `ca-certificates`. Hầu hết các bản Linux có sẵn gói này.

Dựng hai gói từ mã nguồn cần Rust và [zig](https://ziglang.org/download): `scripts/build-cli.sh`, kết quả ở `dist/`.

## Đọc màn hình

| Thấy | Nghĩa là |
|---|---|
| Hình thoi hổ phách | Đường đi đã đổi. Bấm vào để so sánh trước và sau |
| Vạch đỏ dưới đồ thị | Mất gói |
| Thanh đỏ trong bảng hop | Phần mất gói kéo dài tới tận đích, tức là mất thật |
| Thanh xám trong bảng hop | Riêng router đó bớt trả lời ping, đường truyền vẫn tốt |
| Vòng tròn rỗng | Hop không trả lời |

- Bấm vào một hop để thêm hoặc bớt đồ thị của hop đó. **Tất cả hop** hiện mọi hop cùng lúc, chung trục thời gian và chung thang ms.
- Bấm vào tên hop ở đầu một đồ thị để đổi sang hop khác, hoặc để ẩn đồ thị đó.
- Bấm **Đổi đường** ở góc phải một đồ thị để ẩn hoặc hiện các vạch đổi đường của riêng đồ thị đó.
- **So sánh hai thời điểm** đặt hai mốc A và B lên đồ thị. Kéo chúng tới bất kỳ lúc nào để so hai đường.
- Khoảng xem từ 10 phút tới 30 ngày. **Tuỳ chọn** thì gõ hai đầu của khoảng, viết như `26/12/2026 08:00`, `26/12` hoặc `8h30`. Hai nút ‹ và › xem sớm hơn hoặc muộn hơn.
- Bấm chuột phải vào hop để chép địa chỉ hoặc tên máy.

## IPv6

Gõ thẳng địa chỉ IPv6 vào ô thêm đích thì được đo ngay. Với tên miền, chọn cách đo ở hàng nút dưới ô đó:

| Chọn | Đo qua |
|---|---|
| **Tự chọn** | IPv4, hoặc IPv6 nếu tên miền hay mạng của bạn chỉ có IPv6 |
| **IPv4**, **IPv6** | Đúng loại đó |
| **Cả hai** | Thêm hai đích, để so xem đường IPv4 hay IPv6 tốt hơn |

Đích đo qua IPv6 có tên dạng `vnexpress.net (IPv6)`. Địa chỉ dài quá chỗ thì được rút ở giữa; rê chuột vào để xem đủ.

## Tổng quan

![Trang tổng quan](docs/tong-quan.png)

Mở **Tổng quan** ở đầu cột bên trái để thấy mọi đích cùng lúc, mỗi đích một thẻ. Số liệu tính trong 10 phút gần nhất, và bắt đầu lại khi đường đổi. Chọn được 1 tới 4 cột, tuỳ cửa sổ rộng bao nhiêu.

| Màu | Độ trễ | Mất gói |
|---|---|---|
| Xanh, *Tốt* | Dưới nửa mức | Không mất |
| Vàng, *Cần chú ý* | Từ nửa mức | Có mất nhưng chưa tới mức |
| Đỏ, *Kém* | Chạm mức | Chạm mức |
| Xám, *Không phản hồi* | Không trả lời | Mất hết |

Mức là mức độ trễ và mất gói đặt cho từng đích ở trang **Cảnh báo**, lúc đầu là 150 ms và 10%. Tắt báo thì mức vẫn dùng để tô màu.

- Ô không tô màu: chỉ riêng router đó trả lời ping ít hoặc chậm. Các hop sau vẫn tốt nên đường truyền không hỏng.
- Bấm vào một hop thì đồ thị cột ở dưới thẻ vẽ hop đó, bấm lần nữa thì về đích. Cột đỏ nhạt cao hết cỡ là mất gói.
- Hop màu tím đã đổi đường trong 24 giờ qua. Ô **Đổi đường** để ẩn các dấu này hoặc chỉ xem hop đã đổi. **Đặt lại dấu** thì chỉ đánh dấu những lần đổi từ lúc đó, lịch sử vẫn còn nguyên.
- Bấm vào một lần đổi đường trong thẻ để so sánh trước và sau. Nút ba chấm có tạm dừng và xuất báo cáo.
- **Chế độ 2 dòng** ẩn cột bên trái và thu gọn thẻ cho vừa hai hàng, hợp để mở cả ngày trên màn hình lớn.

## So sánh 2 tới 5 đồ thị

![Trang so sánh đồ thị](docs/so-sanh.png)

Mở **So sánh đồ thị** ở cột bên trái rồi chọn số đồ thị: 2, 3, 4 hoặc 5. Mỗi đồ thị có hai ô để chọn đích và hop, nên so được nhiều đích với nhau, hoặc nhiều hop của cùng một đích.

Các đồ thị chung trục giờ và chung thang ms, nhìn là biết các đường có chậm cùng lúc hay không. Rê chuột thì thấy số đo của mọi đồ thị ở cùng một lúc. Bấm vào một vạch đổi đường thì mở đích đó, với đường trước và sau lần đổi ấy. Cách bày được nhớ cho lần mở sau.

## Xuất hình, báo cáo HTML và CSV

![Hình đã xuất](docs/hinh-xuat.png)

Nút **Xuất báo cáo** có ở trang của từng đích, ở trang so sánh, và trong nút ba chấm của từng thẻ ở trang tổng quan. Trong hình là các đồ thị đang mở, tỉ lệ mất gói, các lần mất kết nối và đổi đường.

1. Chọn **Giờ**, **Ngày**, **Tháng** hoặc **Tuỳ chọn**. Hai nút ‹ và › lùi, tiến từng giờ, từng ngày, từng tháng.
2. Bấm **Lưu hình**, **Lưu HTML** hoặc **Lưu CSV**. Tệp nằm ở thư mục `HopRe` trong thư mục ảnh của bạn, không ghi đè tệp cũ.

| Loại | Có gì | Dùng khi |
|---|---|---|
| Hình PNG | Đúng như phần xem trước | Gửi nhanh qua Zalo, e-mail |
| Trang HTML | Kết luận mất gói từ hop nào, đồ thị rê chuột xem được số, bảng hop, từng lần đổi đường và sự cố | Gửi nhà mạng, in ra. Một tệp duy nhất, mở không cần mạng |
| Bảng số CSV | Từng số đo của mọi hop, mỗi đích một tệp | Tự tính toán bằng Excel hoặc công cụ khác |

Cột trong tệp CSV: `time`, `host`, `hop`, `address`, `rtt_ms`, `lost`, `sent`, `min_ms`, `max_ms`. Hop `dich` là chính đích, viết như vậy ở cả hai thứ tiếng. Mỗi dòng là một lần đo (`sent` là 1). Khoảng dài quá 1.048.575 dòng, là mức Excel mở được, thì mỗi dòng là một phút: `rtt_ms` là trung bình, `lost` là số gói mất. Số đo cũ hơn 7 ngày cũng chỉ còn theo phút. Khoảng nhiều tháng vẫn có thể vượt mức đó, khi ấy nên xuất từng tháng.

Số trong CSV dùng dấu chấm thập phân. Nếu Excel trên máy dùng dấu phẩy thì mở bằng **Data > From Text/CSV** và chọn kiểu *English (United States)*, kẻo số bị hiểu sai.

Báo cáo chỉ có những lúc chương trình đang đo. Muốn có trọn một tháng thì phải để chương trình chạy trọn tháng đó.

## Cảnh báo

![Trang cảnh báo](docs/canh-bao.png)

Mở **Cảnh báo** ở đầu cột bên trái rồi chọn điều cần báo cho từng đích. Mất kết nối và đổi đường được bật sẵn.

| Cần báo | Bắt đầu | Hết |
|---|---|---|
| Mất kết nối | Đích đang trả lời ping bỗng im 3 lần đo liền | Trả lời lại |
| Đổi đường | Xem *Khi nào thì báo đổi đường* ở dưới | |
| Độ trễ quá mức | Trung bình của một phút gần nhất cao hơn mức đã đặt | Xuống dưới 90% của mức |
| Mất gói quá mức | Tỉ lệ trong 5 phút gần nhất cao hơn mức đã đặt | Xuống dưới 90% của mức |
| Cổng TCP | 3 lần liền không nối được | Nối được |
| Cổng UDP | 3 lần liền bị từ chối, hoặc cổng từng trả lời nay im 3 lần liền | Trả lời, hoặc thôi bị từ chối |

- Cổng được thử 10 giây một lần. Với TCP, chương trình nối vào rồi ngắt ngay, nên nhật ký của máy chủ sẽ có các lần nối này.
- Cổng UDP im lặng chưa chắc là hỏng, vì nhiều dịch vụ không trả lời gói lạ. Cổng như vậy hiện là *không rõ* và không báo. Riêng cổng 53, 123 và 3478 được hỏi đúng kiểu DNS, NTP và STUN.
- Mỗi sự cố có một tin lúc bắt đầu và một tin lúc hết, kèm thời gian kéo dài. Nhiều đích hỏng cùng lúc thì gộp thành một tin.
- Đích chập chờn liên tục thì tin Zalo và Telegram thưa dần, tới 15 phút một tin. Tin sau kể đủ mọi việc từ tin trước.
- Mất mạng thì tin đợi tới khi có mạng, lâu nhất 24 giờ, kể cả khi đã tắt rồi mở lại chương trình. Tin luôn ghi giờ xảy ra sự việc.
- Tin chỉ có tên hoặc địa chỉ đích, sự việc và giờ. Không có tên máy đang chạy hay tên người dùng.
- Mọi sự việc đều được ghi vào **Nhật ký** ở cuối trang, kể cả khi không gửi đi đâu.

### Nối Zalo

1. Trong Zalo, tìm *Zalo Bot Manager* rồi chọn **Tạo bot**. Tên bot phải bắt đầu bằng chữ *Bot*. Zalo gửi mã của bot vào tin nhắn.
2. Ở trang **Cảnh báo**, bấm **Nối bot** ở dòng Zalo rồi dán mã đó vào.
3. Dùng tài khoản sẽ nhận cảnh báo nhắn một câu bất kỳ cho bot. Tên tài khoản đó hiện ra thì bấm **Gửi cho**.
4. Bấm **Gửi thử** để chắc chắn tin tới nơi.

Zalo giới hạn số tin mỗi tháng của một bot. Hết hạn mức thì trang **Cảnh báo** nói rõ.

### Nối Telegram

Làm như Zalo, nhưng tạo bot bằng cách nhắn `/newbot` cho *@BotFather*. Muốn cả nhóm cùng nhận thì thêm bot vào nhóm. Nhiều nhà mạng ở Việt Nam chặn Telegram, và máy đang chạy chương trình không vào được Telegram thì cũng không gửi được cảnh báo.

## Khi nào thì báo đổi đường

- Địa chỉ mới phải giữ nguyên 3 vòng đo liên tiếp. Ở những hop chưa từng trả lời đủ 10 vòng bằng đúng một địa chỉ, như lúc vừa thêm đích, thì phải giữ nguyên 10 vòng. Giờ được ghi vẫn là lúc đường mới bắt đầu.
- Hop im lặng không bị coi là đổi đường.
- Hop có nhiều địa chỉ luân phiên do nhà mạng chia tải thì chỉ được ghi chú `+1`, `+2` cạnh địa chỉ. Bản Windows gặp nhiều hơn, vì Windows không cho giữ mọi gói đi cùng một nhánh.
- Mở lại chương trình thì đường đi được so với lần chạy trước, nên lần đổi xảy ra lúc đang tắt vẫn được phát hiện.

## Nên biết

- Bản có màn hình chỉ đo, ghi và báo khi cửa sổ đang mở. Thu nhỏ hay che cửa sổ thì vẫn chạy tiếp.
- Theo dõi nhiều đích thì mọi vòng đo đều đi qua vài router đầu tiên, và router thường giới hạn số ping nó trả lời. Các hop đầu vì vậy có thể hiện mất gói màu xám. Tăng **Đo mỗi** thì sẽ bớt.
- Đo IPv6 cần nhà mạng và router đã bật IPv6. Chưa có thì đích đó báo là máy không có đường ra IPv6, các đích IPv4 không bị ảnh hưởng.
- Trên Windows, phần đo IPv6 chưa chạy thử được lần nào, vì Wine không có hàm gửi ping IPv6.
- Bản 0.5.0 đổi cách ghi lịch sử. Đã mở bằng bản này thì các bản cũ hơn không đọc được lịch sử nữa.
- `hopre-cli` 0.8.0 đã được cài và chạy thử trong máy ảo Debian 12, Ubuntu 16.04, CentOS 7, Rocky Linux 9, Fedora 45, openSUSE Leap 15.6, Arch và Alpine 3.22. Bản cho chip ARM mới được thử trên Alpine giả lập, chưa thử trên máy ARM thật.
- Bản Windows mới được thử bằng Wine trên Ubuntu, chưa thử trên máy Windows thật.
- Dữ liệu chỉ nằm trên máy đang chạy: `~/.local/share/hopre` trên Ubuntu, `%LOCALAPPDATA%\hopre` trên Windows. Số đo chi tiết giữ 7 ngày, khoảng 30 MB mỗi đích nếu đo 2,5 giây một lần, đích IPv6 thì khoảng gấp đôi. Bản tóm tắt từng phút giữ 13 tháng, khoảng 6 MB mỗi đích mỗi tháng. Các lần đổi đường được giữ cho tới khi xoá đích.
- Nhật ký cảnh báo giữ 13 tháng, trang **Cảnh báo** hiện 500 sự việc gần nhất.
- Mã bot nằm trong tệp `noi-nhan.json` ở thư mục đó, dạng chữ thường. Trên Ubuntu chỉ chủ máy đọc được tệp này. Ai có mã thì nhắn được bằng bot của bạn, nên đừng gửi tệp này cho người khác. Tệp lịch sử đo không chứa mã bot.

## Dùng cho đúng

Chỉ theo dõi máy của bạn, máy bạn được phép theo dõi, hoặc dịch vụ công cộng với nhịp đo vừa phải. Người dùng tự chịu trách nhiệm về những nơi mình đo.

## Phát triển

```bash
cargo test                # tất cả, khoảng 20 giây sau khi biên dịch
cargo test --no-default-features --features cli --lib --test cli    # riêng phần của hopre-cli
cargo test --test lab     # đổi đường, router chết, rút dây và cổng hỏng, bằng gói tin thật trong mạng ảo
PICTURES=/tmp cargo test --test ui pictures -- --ignored    # dựng ảnh mọi trang để xem bằng mắt, hơn một phút
```

Ảnh bản tiếng Anh thì thay `pictures` bằng `english_pictures`. Chỉ cần ảnh của vài trang thì thêm `PAGES`, ví dụ `PAGES=so-sanh,xuat`. Các trang có sẵn: `chinh`, `tong-quan`, `so-sanh`, `nho`, `xuat`, `canh-bao`, `noi-bot`, `loi`, `ipv6`.

Kiểm thử bản Windows ngay trên Ubuntu, cần cài Wine:

```bash
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine cargo test --lib --target x86_64-pc-windows-gnu
```

| Thư mục | Nội dung |
|---|---|
| `src/lang.rs` | Hai thứ tiếng. Mỗi câu viết cả hai cách cạnh nhau, ngay chỗ dùng nó |
| `src/net` | Gửi và nhận gói tin, lịch đo theo vòng, thử cổng, tìm tên máy. Phần riêng của từng hệ điều hành nằm trong `socket/` |
| `src/route` | Phát hiện đổi đường, căn hai đường để so sánh |
| `src/alert` | Các quy tắc cảnh báo |
| `src/send` | Viết tin, gộp tin, gửi lên màn hình, Zalo và Telegram |
| `src/monitor.rs`, `src/monitor` | Chạy việc đo và cảnh báo cho mọi đích, ghi xuống đĩa |
| `src/history.rs`, `src/store.rs` | Đọc lại lịch sử, lưu trữ SQLite |
| `src/report.rs`, `src/stats.rs` | Tính số liệu cho đồ thị và cho hình xuất ra |
| `src/report` | Ghi tệp HTML và CSV |
| `src/main.rs`, `src/home.rs` | Mở cửa sổ, nơi cất dữ liệu, chặn mở hai lần |
| `src/health.rs` | Kết luận tốt, cần chú ý hay kém, dùng chung cho cả hai bản |
| `src/ui` | Giao diện |
| `src/cli`, `src/bin/hopre-cli.rs` | Bản dòng lệnh: dịch vụ, các lệnh, bảng chữ |
| `build.rs`, `scripts` | Gắn biểu tượng cho tệp `.exe`, dựng bản Windows và bản dòng lệnh, cài vào menu Ubuntu hoặc thành dịch vụ |

## Tác giả

[lploi91](https://github.com/lploi91)

## Giấy phép

Mã nguồn theo [giấy phép MIT](LICENSE). Bản quyền các thư viện đi kèm ghi ở [THIRD-PARTY.txt](THIRD-PARTY.txt), phông chữ Asap theo [SIL Open Font License](assets/fonts/OFL.txt). Đổi thư viện thì chạy lại `scripts/licenses.py`.

HopRe là dự án độc lập, không liên quan tới PingPlotter của Pingman Tools.
