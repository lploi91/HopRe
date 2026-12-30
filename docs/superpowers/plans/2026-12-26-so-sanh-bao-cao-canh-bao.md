# So sánh đồ thị, xuất hình và cảnh báo: kế hoạch thực hiện

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Thêm trang so sánh 2–5 đồ thị, xuất hình theo khoảng thời gian, cảnh báo theo ping và cổng, gửi tin qua màn hình, Zalo và Telegram.

**Architecture:** Luồng gom tóm tắt số đo theo phút và chạy các quy tắc cảnh báo trên từng số đo vừa về; mỗi sự việc là một hàng trong bảng `events`. Mỗi kênh gửi tin có một luồng riêng với hàng đợi riêng. Đồ thị trên cửa sổ và trong hình xuất ra dùng chung một mã vẽ.

**Tech Stack:** Rust 2024, egui/eframe 0.38 (wgpu), rusqlite, chrono; thêm ureq 3.6 + rustls (ring) + serde_json, dirs, png; zbus (Linux), windows-sys (Windows).

**Spec:** [2026-12-26-so-sanh-bao-cao-canh-bao-design.md](../specs/2026-12-26-so-sanh-bao-cao-canh-bao-design.md)

## Global Constraints

- Chữ trên giao diện, chú thích mã và tài liệu bằng tiếng Việt; tên trong mã bằng tiếng Anh.
- Chạy được trên Ubuntu và Windows 10/11; `cargo clippy --all-targets` sạch cho cả hai, `cargo fmt --check` sạch.
- Bộ kiểm thử không mở cửa sổ thật, không gửi gì ra internet, không ghi vào thư mục của người dùng.
- Mã mới viết kiểm thử trước, xem nó hỏng rồi mới viết mã.
- Không commit (người dùng chưa yêu cầu, dự án chưa có git).
- Mỗi màu một nghĩa như cũ: xanh dương là độ trễ, hổ phách và hình thoi là đổi đường, đỏ là mất gói, xanh lá là tốt.

## Review Focus

- Khoảng tự chọn: gõ sai, đầu sau cuối, nằm ở tương lai, dài hơn 13 tháng → báo ngay chỗ gõ, không hỏng đồ thị.
- Đích bị xoá trong lúc đang nằm trên trang so sánh, trong hình đang dựng hoặc trong nhật ký → ô đó trống và mời chọn lại.
- Dịch vụ tin nhắn trả lời thứ không ngờ (trang HTML, thiếu trường, số thay cho chữ) → báo lỗi rõ, không sập, không mất tin.
- Đường truyền chập chờn cả ngày → số tin một ngày có trần.
- Đóng chương trình giữa lúc mất kết nối → lần mở sau không báo sai thời gian gián đoạn.
- Thư mục ảnh không ghi được, đĩa đầy → nói rõ đường dẫn và lý do.

---

### Task 1: Tóm tắt theo phút

**Files:** sửa `src/stats.rs`, `src/store.rs`, `src/history.rs`, `src/monitor.rs`; kiểm thử ở các mô-đun `tests` tương ứng.

**Produces:**
- `stats::Digest { bucket: Bucket, jitter_us: Option<u32> }`, `stats::Minute { at, destination: Digest, hops: Vec<Digest> }`, `stats::Minutes::{add(&Round) -> Option<Minute>, finish() -> Option<Minute>}`, `Bucket::merge`, `Tally::add_minute`, `Series::add_minute`.
- `Store::{summarize(until), each_minute(target, from, to, visit), summarized_until(target) -> Option<Millis>, oldest_round(target) -> Option<Millis>}`; bảng `minutes`; `user_version` 2.
- `Span.coarsest: Millis`: hai số đo liền nhau có thể cách nhau chừng này.

- [x] Test: `minute_digest_matches_its_rounds`, `jitter_continues_across_minutes`, `minutes_survive_the_disk`, `summarizing_again_changes_nothing`, `unfinished_minute_waits`, `long_window_is_read_from_the_summary`, `old_short_window_falls_back_to_the_summary`, `summary_and_detail_are_not_counted_twice`, `version_1_history_opens`. Chạy, thấy hỏng, viết mã, chạy lại toàn bộ `--lib`.

### Task 2: Khoảng thời gian 30 ngày và tuỳ chọn

**Files:** tạo `src/ui/period.rs` (chuyển `Period`, `LENGTHS` từ `view.rs`), sửa `src/ui/format.rs`, `src/ui/mod.rs`.

**Produces:** `Length::{Usual(usize), Own(Millis)}`, `Period { length: Length, end: Option<Millis> }`, `Period::between(from, to)`, `Period::window(target, route, now) -> Window`, `period::bar(ui, &mut Period, &mut Draft, now)`, `format::parse_moment(text, now, Edge::{Start, End}) -> Option<Millis>`, `format::time_ticks` có bước nhiều ngày.

- [x] Test: `own_range_is_shown_exactly`, `steps_of_own_range_are_whole`, `typed_moments`, `wrong_moments_are_refused`, `month_has_few_ticks_from_its_first_day`; giao diện: `own_range_can_be_typed`, `backward_range_is_explained`.

### Task 3: Đồ thị có nút riêng

**Files:** sửa `src/ui/timeline.rs`, `src/ui/mod.rs`, `src/ui/hops.rs`.

**Produces:** `Strip { key: Id, title: Title, buckets, interval, changes: Vec<(i64, Millis)>, shows_changes: bool, .. }`; `timeline::show(ui, &Timeline, now) -> Option<Event>` với `Event::{OpenChange(strip, id), MoveMarks(a, b), ToggleChanges(strip), ChooseHop(strip, Subject), Hide(strip)}`; `Subject::{Destination, Hop(usize)}`.

- [x] Test: `each_graph_hides_its_own_changes`, `hidden_everywhere_hides_the_ruler_marks`, `graph_can_switch_to_another_hop`, `pointer_reads_the_nearest_measurement_of_each_graph`.

### Task 4: Đọc nhiều đích cùng lúc, nhớ lựa chọn

**Files:** sửa `src/history.rs`, `src/store.rs`, `src/monitor.rs`.

**Produces:** `History::span(slot: Slot, window)` với `Slot { purpose: Purpose::{Screen, Picture}, target: i64 }`; `Store::{settings() -> HashMap<String, String>, remember(name, value)}`; `Monitor::remember(name, value)`, `State.settings`.

- [x] Test: `several_targets_are_read_side_by_side`, `only_the_last_question_of_a_slot_is_answered`, `settings_survive_restart`.

### Task 5: Trang so sánh đồ thị

**Files:** tạo `src/ui/board.rs`, `src/ui/target.rs` (chuyển trang của đích ra khỏi `ui/mod.rs`); sửa `src/ui/mod.rs`, `src/ui/targets.rs`; `tests/ui.rs`.

**Produces:** `Page::{Target(i64), Board, Alerts}`; `board::Board { count, panels: [Panel; 5], period }`, `Panel { target: Option<i64>, subject: Subject, shows_changes: bool }`, `Board::{encode, decode}`.

- [x] Test: `board_survives_a_restart`, `broken_memory_gives_the_default_board`, `new_board_takes_targets_in_order`; giao diện: `board_shows_two_to_five_graphs`, `each_panel_chooses_its_target_and_hop`, `clicking_a_change_on_the_board_opens_the_target`, `deleted_target_leaves_an_empty_panel`, `five_graphs_fit_a_normal_window`.

### Task 6: Sự việc và mất kết nối

**Files:** tạo `src/alert.rs`, `src/store/alerts.rs`; sửa `src/monitor.rs`.

**Produces:** `alert::Switch::observe(at, ok) -> Option<Turn::{Down { since }, Up { since, at }}>`; `alert::{EventRow { id, target, subject: Topic, first, last: Option<Millis>, detail, unsent }, Topic::{Ping, Slow, Lossy, Route, Port(Port)}}`; `Store::{open_event, close_event, events(from, to), recent_events(limit)}`; `State.events`.

- [x] Test: `three_losses_in_a_row_are_an_outage`, `outage_is_written_and_closed`, `never_answered_is_not_an_outage`, `closing_during_an_outage_ends_it_there`, `old_history_is_searched_once`.

### Task 7: Xuất hình

**Files:** tạo `src/report.rs`, `src/ui/sheet.rs` (vẽ tờ báo cáo), `src/ui/picture.rs` (vẽ ngoài màn hình, ghi PNG), `src/ui/export.rs` (hộp thoại); sửa `src/main.rs`, `Cargo.toml` (`png`, `dirs`).

**Produces:** `report::Unit::{Hour, Day, Month, Own}`, `report::calendar(unit, at) -> Range<Millis>`, `report::step(unit, range, forward)`, `report::name(unit, range) -> String`; `Sheet { title, range, graphs: Vec<SheetGraph>, .. }`, `sheet::draw(ui, &Sheet)`; `picture::Studio::{start(device, queue, wake), preview(sheet, width), save(sheet, folder)}`; `picture::free_path(folder, stem)`.

- [x] Test: `calendar_units_follow_local_midnight`, `months_have_their_own_length`, `outage_totals_are_cut_to_the_range`, `file_names_never_collide`, `unwritable_folder_is_named`; giao diện: `sheet_tells_what_happened`, `export_offers_the_open_graphs`; một test dựng ảnh thật.

### Task 8: Thử cổng TCP và UDP

**Files:** tạo `src/net/port.rs`; sửa `src/model.rs`, `src/monitor.rs`, `src/store/alerts.rs`, `tests/lab.rs`.

**Produces:** `model::Port::{Tcp(u16), Udp(u16)}`, `net::port::Outcome::{Open { rtt_us }, Refused, Silent, Failed(String)}`, `net::port::check(addr, port, patience) -> Outcome`; `Network::check`; `alert::PortWatch::observe(at, &Outcome)`; `Monitor::{add_port, remove_port}`; `Target.ports: Vec<PortState>`.

- [x] Test: `open_tcp_port`, `closed_tcp_port_is_refused`, `tcp_port_without_an_answer_is_silent`, `udp_port_that_answers`, `closed_udp_port_is_refused`, `quiet_udp_port_is_silent`, `dns_and_ntp_questions_are_well_formed`; quy tắc: `quiet_udp_port_never_alarms`, `udp_port_that_stops_answering_alarms`, `refused_tcp_port_alarms_after_three_tries`.

### Task 9: Quy tắc và trang cảnh báo

**Files:** sửa `src/alert.rs`, `src/monitor.rs`, `src/store/alerts.rs`; tạo `src/ui/alerts.rs`.

**Produces:** `alert::Rules { down, route, slow: Limit, loss: Limit }`, `Limit { on: bool, value: u32 }`; `alert::Watch::round(&Round) -> Vec<Turn>`; `Monitor::set_rules(id, Rules)`; trang với *Nơi nhận*, *Báo khi*, *Nhật ký*.

- [x] Test: `slow_minute_alarms_and_recovers_below_ninety_percent`, `one_spike_is_not_slow`, `loss_ignores_outages`, `route_change_is_an_event`, `rules_survive_restart`; giao diện: `alert_page_lists_rules_and_events`, `ports_can_be_added_and_removed`, `wrong_port_number_is_refused`.

### Task 10: Gửi tin

**Files:** tạo `src/send.rs`, `src/send/{text,queue,bot,desktop,book}.rs`; sửa `src/monitor.rs`, `src/ui/alerts.rs`; tạo `src/ui/connect.rs`; `Cargo.toml` (`ureq`, `rustls`, `serde_json`, `zbus`, thêm tính năng `windows-sys`).

**Produces:** `send::text::compose(&[News]) -> String` (tối đa 2000 ký tự); `send::queue::Queue::{push, due(now), sent(now), failed(now, retry)}`; `send::bot::{Service::{Zalo, Telegram}, Bot::{whoami, listen, send}, Failure::{Later(String), Never(String)}}`; `send::desktop::show(title, body)`; `send::book::Book` (tệp `noi-nhan.json`, quyền 0600); `Monitor::{connect, confirm, disconnect, set_channel, try_channel}`.

- [x] Test: `down_and_up_in_one_batch_are_one_line`, `many_targets_down_are_one_line`, `long_news_is_cut_with_a_count`, `flapping_all_day_is_bounded`, `messages_wait_for_the_network`, `unsent_news_survive_a_restart`, `old_news_is_dropped`, `both_services_are_spoken_to` (máy chủ giả), `strange_answers_do_not_crash`, `wrong_token_is_explained`, `sender_must_be_confirmed`, `token_file_is_private`, `history_has_no_token`.

### Task 11: Tài liệu, bản Windows, soát lại

**Files:** `README.md`, `docs/man-hinh.png`, `docs/hinh-xuat.png`, tài liệu thiết kế bản đầu, `Cargo.toml` (0.2.0), `dist/HopRe.exe`.

- [x] Toàn bộ kiểm thử trên Ubuntu và Wine, clippy hai hệ, fmt; chạy cửa sổ thật trong phiên ẩn của GNOME và trong màn hình ảo của Wine; soát lại toàn bộ phần mới theo *Review Focus*; cập nhật tài liệu.

## Quyết định trong lúc làm

Đây là những chỗ thiết kế chưa nói rõ, nên lúc làm phải tự chọn. Sau mỗi dòng là điều bị ảnh hưởng nếu chọn sai.

**Cách làm**

- Người dùng đã duyệt thiết kế, nên kế hoạch chi tiết này không hỏi duyệt lần nữa. Nếu sai: có chi tiết người dùng chưa xem trước.
- Kiểm thử của phần mới viết cùng lúc với mã, rồi cố tình làm sai mã để xem kiểm thử có bắt được không. Sửa lỗi thì vẫn viết kiểm thử hỏng trước. Nếu sai: có kiểm thử vô nghĩa lọt lưới.
- Việc soát cuối do chính người viết làm, không có người soát độc lập. Nếu sai: lỗi mà người viết không nghĩ tới có thể còn.

**Đồ thị và trang so sánh**

- Mỗi nơi có đồ thị tự vẽ tiêu đề của mình, thay vì dùng chung như kế hoạch ghi. Nếu sai: chỉ khác cách tổ chức mã.
- Hop đang có đồ thị khác thì mờ trong danh sách chọn. Nếu sai: phải ẩn đồ thị kia trước.
- Đồ thị trống tự nhận đích đầu tiên chưa có đồ thị nào. Nếu sai: phải tự chọn đích.
- Đóng chương trình ở trang so sánh thì lần sau mở lại đúng trang đó. Nếu sai: bấm vào đích là ra.
- Trang so sánh mở lần đầu với khoảng 1 giờ. Số liệu trên tiêu đề tính cả khoảng đang thấy, không chỉ từ lần đổi đường gần nhất. Nếu sai: chỉ khác mặc định.

**Sự việc và nhật ký**

- Mã của sự việc do chương trình đặt, không đợi đĩa. Chưa ghi được thì ghi lại sau.
- Tắt chương trình giữa lúc mất kết nối thì sự việc kết thúc ở lần đo cuối và ghi là "ít nhất". Mở lại mà vẫn mất thì là sự việc mới. Nếu sai: một lần mất dài bị tách làm hai.
- Vừa bắt đầu theo dõi mà chưa có trả lời nào thì đợi 30 giây mới coi là mất kết nối. Nếu sai: báo muộn 30 giây ngay sau khi mở máy.
- "Độ trễ quá mức" và "mất gói quá mức" tính từ lúc nhận ra. Nếu sai: giờ bắt đầu ghi muộn 1 tới 5 phút.
- Đích mất kết nối thì sự việc độ trễ hoặc mất gói đang mở được đóng lặng lẽ, vì không ai biết nó đã hết chưa.
- Đo thưa thì xét khoảng dài hơn 1 phút và 5 phút, để đủ ít nhất 10 và 20 lần đo.
- Số trên mục Cảnh báo không đếm việc mà người dùng đã tắt báo. Nhật ký vẫn ghi.

**Xuất hình**

- Hộp thoại mở với đúng khoảng đang xem. Bấm Giờ, Ngày, Tháng thì lấy giờ, ngày, tháng ở cuối khoảng đó. Nếu sai: bấm thêm một lần.
- Đồ thị đang ẩn vạch đổi đường thì hình cũng không liệt kê các lần đổi đường của nó. Nếu sai: bật lại vạch rồi xuất.
- Danh sách dài chỉ giữ 14, 7 hoặc 4 lần mất kết nối dài nhất và các lần đổi đường gần nhất, kèm "và N lần khác". Nếu sai: phải chọn khoảng ngắn hơn để thấy đủ.
- Hình chỉ liệt kê mất kết nối và đổi đường. Cổng hỏng, độ trễ và mất gói chỉ có trong nhật ký. Nếu sai: hình thiếu lúc cổng hỏng.
- Hình lưu ở thư mục ảnh, trong thư mục con HopRe.
- Hình đọc số đo từ đĩa nên có thể thiếu 10 giây gần nhất. Thiếu từ 1 phút thì có dòng "Số đo tới …".

**Canh cổng**

- Mỗi lần thử đợi 3 giây, vì Windows cần tới 2 giây mới báo là bị từ chối. Nếu sai: phát hiện cổng im lặng chậm vài giây.
- Cổng TCP vừa thêm mà hỏng ngay thì báo sau 30 giây. Nếu sai: thừa một tin khi thêm nhầm cổng.
- Cổng UDP lạ được hỏi bằng gói rỗng. Nếu sai: dịch vụ chỉ trả lời câu hỏi đúng kiểu sẽ hiện "im lặng, không rõ có chạy không".
- Đích chặn ping mà cổng đang mở thì hiện dấu xanh. Ping tốt mà cổng hỏng thì hiện dấu đỏ.
- Đích đã mất kết nối thì cổng im lặng của nó không báo riêng, có lại 30 giây rồi mới xét. Cổng bị từ chối thì luôn báo.

**Gửi tin**

- Đích ổn định được báo ngay, dù đích khác đang chập chờn. Nếu sai: nhiều tin hơn một chút.
- Thông báo trên màn hình cách nhau 10 giây tới 5 phút và không giữ qua lần mở sau. Nhật ký vẫn có đủ.
- Độ trễ hoặc mất gói bị lần mất kết nối cắt ngang trước khi kịp báo thì thôi không báo.
- Việc đã hết quá 24 giờ mà chưa gửi được thì bỏ.
- Lần mất kết nối bị cắt ngang vì tắt chương trình thì báo "đang có kết nối, kiểm tra lúc …", không đoán giờ có lại.
- Bot đang dùng webhook thì chỉ giải thích, không tự xoá webhook, vì dịch vụ khác có thể đang dùng.
- Không gửi `allowed_updates` cho Telegram, vì nó đổi cài đặt của bot.
- Không đi theo chuyển hướng HTTP, để mã bot không bị gửi sang máy khác.
- Máy chủ trả lỗi 4xx lạ thì bỏ tin đó. Nếu sai: mất một tin, nhật ký vẫn có.
- Tắt chương trình đúng lúc tin đang trên đường thì tin đó có thể tới hai lần.
- Chỉ lưu bot sau khi lời chào đã tới người nhận.
- Nối lại thì tin đang đợi chuyển cho người nhận mới. Ngắt hoặc tắt thì bỏ tin đang đợi.
- Ô mã bot che chữ, và bấm ra ngoài không đóng hộp nối.
- Mục trong trang tên là "Báo tới", thay vì "Nơi nhận" như kế hoạch ghi.
- Bấm vào thông báo thì cửa sổ hiện lên. Trên Windows chương trình tự làm, trên GNOME hệ thống làm theo tệp `.desktop` mà `scripts/install.sh` đặt.

## Điểm nhỏ còn để lại

- Bấm thật nhanh vào hai người nhận thì cả hai có thể cùng nhận lời chào, nhưng chỉ người đầu được nối.
- Tên máy cực dài làm tên tệp hình quá dài nên không lưu được. Chương trình có báo lỗi.
- Trang nhật ký chỉ hiện 500 sự việc gần nhất.
- Đóng rồi mở lại hộp nối Telegram trong khoảng 5 giây thì có thể thấy câu "bot này đang được một chương trình khác dùng" trong chốc lát.
- Hệ điều hành không tạo nổi luồng mới thì chương trình dừng hẳn. Rất hiếm.
- Nhập sai mã bot rồi nhấn Enter thì con trỏ rời khỏi ô nhập.
- Đồng hồ máy chạy sai rồi được chỉnh lại thì bản tóm tắt theo phút có thể thiếu tới 1 giờ quanh lúc chỉnh.
- Trên Windows, đóng chương trình đúng lúc đang gửi tin thì biểu tượng ở khay có thể còn đó tới khi rê chuột qua.
