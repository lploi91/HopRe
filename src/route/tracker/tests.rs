use super::super::testing::*;
use super::*;

/// Chưa đổi đường lần nào.
const NONE: [Millis; 0] = [];

struct Feed {
    tracker: Tracker,
    at: Millis,
    changes: Vec<Millis>,
}

impl Feed {
    fn new() -> Self {
        Self::from(None)
    }

    fn from(baseline: Option<&str>) -> Self {
        Self { tracker: Tracker::new(DEST, baseline.map(route)), at: 0, changes: vec![] }
    }

    /// Mỗi vòng cách nhau 1000 ms.
    fn show(&mut self, times: usize, text: &str) -> &mut Self {
        for _ in 0..times {
            self.at += 1000;
            if let Observed::Changed { at } = self.tracker.observe(&round(self.at, text)) {
                self.changes.push(at);
            }
        }
        self
    }

    fn route(&self) -> Route {
        self.tracker.route().cloned().unwrap_or_default()
    }
}

/// Số ngẫu nhiên cố định, để test lần nào cũng chạy như nhau.
struct Dice(u64);

impl Dice {
    fn chance(&mut self, percent: u64) -> bool {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % 100 < percent
    }

    /// Vài số đầu của các mầm gần nhau còn giống nhau.
    fn shake(&mut self) {
        (0..50).for_each(|_| _ = self.chance(1));
    }
}

#[test]
fn silence_is_never_a_change() {
    let mut f = Feed::new();
    f.show(5, "1 2 3 D").show(50, "1 * 3 D").show(50, "* * * *").show(50, "1 2").show(5, "1 2 3 D");
    assert_eq!(f.changes, NONE);
    assert_eq!(f.route(), route("1 2 3 D"));
}

#[test]
fn rare_answer_is_filled_in_quietly() {
    let mut f = Feed::new();
    f.show(10, "1 * 3 D").show(1, "1 2 3 D").show(10, "1 * 3 D");
    assert_eq!(f.changes, NONE);
    assert_eq!(f.route(), route("1 2 3 D"));
}

#[test]
fn new_address_is_reported_on_the_third_round() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 D").show(2, "1 7 3 D");
    assert_eq!(f.changes, NONE);
    assert!(f.tracker.is_unsure());
    f.show(1, "1 7 3 D");
    assert_eq!(f.changes, [11_000], "thời điểm đổi là vòng đầu tiên thấy đường mới");
    assert_eq!(f.route(), route("1 7 3 D"));
    assert!(!f.tracker.is_unsure());
    f.show(50, "1 7 3 D");
    assert_eq!(f.changes.len(), 1);
}

#[test]
fn silent_rounds_neither_count_nor_reset() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 D").show(2, "1 7 3 D").show(20, "1 * 3 D");
    assert_eq!(f.changes, NONE);
    f.show(1, "1 7 3 D");
    assert_eq!(f.changes, [11_000]);
}

#[test]
fn short_flap_becomes_an_alternate() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 D").show(2, "1 7 3 D").show(10, "1 2 3 D");
    assert_eq!(f.changes, NONE);
    assert_eq!(f.route(), route("1 2|7 3 D"));
}

/// Vài vòng đầu chưa thể phân biệt chia tải với đổi đường; ở đây các địa chỉ phụ đã lộ diện.
#[test]
fn alternating_hops_are_not_a_change() {
    let mut f = Feed::new();
    f.show(1, "1 2 3 D").show(1, "1 7 8 D").show(1, "1 2 3 D");
    let mut dice = Dice(1);
    for _ in 0..2000 {
        let second = if dice.chance(50) { "2" } else { "7" };
        let third = if dice.chance(50) { "3" } else { "8" };
        f.show(1, &format!("1 {second} {third} D"));
    }
    assert_eq!(f.changes, NONE);
    assert_eq!(f.route().hops[1].others.len(), 1);
}

#[test]
fn three_way_load_balancing_is_not_a_change() {
    let mut f = Feed::new();
    f.show(1, "1 2 3 D").show(1, "1 7 3 D").show(1, "1 8 3 D").show(1, "1 2 3 D");
    let mut dice = Dice(7);
    for _ in 0..2000 {
        let second = if dice.chance(33) {
            "2"
        } else if dice.chance(50) {
            "7"
        } else {
            "8"
        };
        f.show(1, &format!("1 {second} 3 D"));
    }
    assert_eq!(f.changes, NONE);
    assert_eq!(f.route().hops[1].others.len(), 2);
}

#[test]
fn alternate_taking_over_is_reported_after_thirty_rounds() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 D").show(2, "1 7 3 D").show(10, "1 2 3 D").show(29, "1 7 3 D");
    assert_eq!(f.changes, NONE);
    f.show(1, "1 7 3 D");
    assert_eq!(f.changes, [23_000]);
    assert_eq!(f.route(), route("1 7|2 3 D"));
}

#[test]
fn alternate_is_forgotten_after_two_hundred_rounds() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 D").show(2, "1 7 3 D").show(201, "1 2 3 D");
    assert_eq!(f.route(), route("1 2 3 D"));
    f.show(3, "1 7 3 D");
    assert_eq!(f.changes.len(), 1);
}

#[test]
fn several_hops_make_one_change() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 4 D").show(1, "1 7 * * D").show(1, "1 * 8 * D").show(1, "1 7 8 9 D");
    assert_eq!(f.changes, [11_000]);
    f.show(10, "1 7 8 9 D");
    assert_eq!(f.changes.len(), 1);
    assert_eq!(f.route(), route("1 7 8 9 D"));
}

#[test]
fn hop_silent_during_the_change_is_filled_in_later() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 4 D").show(3, "1 7 * 9 D");
    assert_eq!(f.route(), route("1 7 * 9 D"));
    f.show(5, "1 7 8 9 D");
    assert_eq!(f.changes.len(), 1);
    assert_eq!(f.route(), route("1 7 8 9 D"));
}

#[test]
fn inserted_hop_is_a_change() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 D").show(3, "1 2 7 3 D");
    assert_eq!(f.changes, [11_000]);
    assert_eq!(f.route(), route("1 2 7 3 D"));
}

#[test]
fn shorter_path_is_a_change() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 4 D").show(3, "1 2 4 D");
    assert_eq!(f.changes, [11_000]);
    assert_eq!(f.route(), route("1 2 4 D"));
}

#[test]
fn shorter_path_is_noticed_even_when_the_old_hop_was_silent() {
    let mut f = Feed::new();
    f.show(10, "1 2 * D").show(3, "1 2 D");
    assert_eq!(f.changes, [11_000]);
    assert_eq!(f.route(), route("1 2 D"));
}

/// Đích trả lời cả những gói có TTL lớn hơn, nên khi gói đúng hop bị mất, đích trông như ở xa hơn.
#[test]
fn lossy_destination_is_not_a_longer_path() {
    let mut f = Feed::new();
    let mut dice = Dice(3);
    let mut sweep = true;
    f.show(1, "1 2 3 D");
    for _ in 0..2000 {
        let mut text = String::from("1 2 3");
        let mut found = false;
        for _ in 0..if sweep { 27 } else { 1 } {
            found = !dice.chance(40);
            text += if found { " D" } else { " *" };
            if found {
                break;
            }
        }
        sweep = !found;
        f.show(1, &text);
    }
    assert_eq!(f.changes, NONE);
    assert_eq!(f.route(), route("1 2 3 D"));
}

#[test]
fn truly_longer_path_with_a_silent_hop_is_reported_eventually() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 D").show(29, "1 2 3 * D");
    assert_eq!(f.changes, NONE);
    f.show(1, "1 2 3 * D");
    assert_eq!(f.changes, [11_000]);
    assert_eq!(f.route(), route("1 2 3 * D"));
}

#[test]
fn unreachable_is_not_a_change() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 D").show(50, "1 2 3 !3").show(50, "1 2 !2 * *").show(5, "1 2 3 D");
    assert_eq!(f.changes, NONE);
    assert_eq!(f.route(), route("1 2 3 D"));
}

#[test]
fn routing_loop_is_a_change() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 D").show(3, "1 2 3 2 3 2 3");
    assert_eq!(f.changes, [11_000]);
    // Đường lặp mới thấy vài vòng nên lần quay về lâu chắc chắn hơn, nhưng vẫn ghi đúng lúc nó xảy ra.
    f.show(10, "1 2 3 D");
    assert_eq!(f.changes, [11_000, 14_000]);
    assert_eq!(f.route(), route("1 2 3 D"));
}

#[test]
fn change_while_closed_is_found() {
    let mut f = Feed::from(Some("1 2 3 D"));
    f.show(3, "1 7 3 D");
    assert_eq!(f.changes, [1000]);
}

#[test]
fn change_back_is_reported_too() {
    let mut f = Feed::new();
    f.show(10, "1 2 3 D").show(10, "1 7 3 D").show(3, "1 2 3 D");
    assert_eq!(f.changes, [11_000, 21_000]);
}

#[test]
fn load_balanced_hop_does_not_hide_a_real_change() {
    let mut f = Feed::new();
    for _ in 0..20 {
        f.show(1, "1 2 3 4 D").show(1, "1 7 3 4 D");
    }
    f.show(1, "1 2 3 9 D").show(1, "1 7 3 9 D").show(1, "1 2 3 9 D");
    assert_eq!(f.changes, [41_000]);
    for _ in 0..20 {
        f.show(1, "1 7 3 9 D").show(1, "1 2 3 9 D");
    }
    assert_eq!(f.changes.len(), 1);
}

#[test]
fn blocked_destination_can_still_change_route() {
    let mut f = Feed::new();
    f.show(20, "1 2 3").show(5, "1 2").show(20, "1 2 3 4").show(3, "1 7 3");
    assert_eq!(f.changes, [46_000]);
}

#[test]
fn nothing_is_known_until_someone_answers() {
    let mut f = Feed::new();
    f.show(5, "* * *").show(5, "");
    assert!(f.tracker.route().is_none());
}

#[test]
fn round_robin_hop_does_not_hide_a_change_that_shifts_it() {
    let mut f = Feed::new();
    for _ in 0..20 {
        f.show(1, "1 2 3 D").show(1, "1 2 8 D");
    }
    f.show(1, "1 2 7 3 D").show(1, "1 2 7 8 D").show(1, "1 2 7 3 D");
    assert_eq!(f.changes, [41_000]);
    for _ in 0..40 {
        f.show(1, "1 2 7 8 D").show(1, "1 2 7 3 D");
    }
    assert_eq!(f.changes.len(), 1);
    assert_eq!(f.route(), route("1 2 7 3|8 D"));
}

/// Mọi hop đều mất trả lời ngẫu nhiên, hop 4 chia tải, và đường đổi thật đúng một lần ở vòng 300.
#[test]
fn noisy_network_reports_exactly_the_real_change() {
    for seed in 0..200 {
        let mut f = Feed::new();
        let mut dice = Dice(seed);
        f.show(1, "1 2 3 4 D").show(1, "1 2 3 5 D").show(1, "1 2 3 4 D");
        let mut sweep = false;
        for number in 4..=600 {
            let path = if number < 300 { ["1", "2", "3"] } else { ["1", "7", "8"] };
            let balanced = if dice.chance(50) { "4" } else { "5" };
            let mut words: Vec<_> = path.into_iter().chain([balanced]).map(|w| if dice.chance(30) { "*" } else { w }).collect();
            let mut found = false;
            for _ in 0..if sweep { 26 } else { 1 } {
                found = dice.chance(70);
                words.push(if found { "D" } else { "*" });
                if found {
                    break;
                }
            }
            sweep = !found;
            f.show(1, &words.join(" "));
        }
        assert_eq!(f.changes.len(), 1, "seed {seed}: {:?}", f.changes);
        assert!((300_000..=305_000).contains(&f.changes[0]), "seed {seed}: báo đổi lúc {}", f.changes[0]);
        let hops: Vec<_> = f.route().hops.iter().map(|h| h.addr).collect();
        assert_eq!((hops[1], hops[2], hops.len()), (Some(ip(7)), Some(ip(8)), 5), "seed {seed}");
    }
}

/// Gói tới đúng hop của đích bị mất ngay vòng đầu tiên, nên đích trông xa hơn thật.
#[test]
fn unlucky_first_round_is_corrected_quietly() {
    let mut f = Feed::new();
    f.show(1, "1 2 3 * D").show(10, "1 2 3 D");
    assert_eq!(f.changes, NONE);
    assert_eq!(f.route(), route("1 2 3 D"));
}

/// Windows tự đánh số gói ping, nên ở chỗ nhà mạng chia tải, mỗi gói đi ngẫu nhiên một nhánh ngay từ vòng đầu.
#[test]
fn balancing_from_the_first_round_is_almost_never_mistaken_for_a_change() {
    let mut mistaken = Vec::new();
    for (hops, ways) in [(1, 2), (2, 2), (5, 2), (1, 4), (3, 4), (1, 8)] {
        for seed in 0..500 {
            let mut f = Feed::new();
            let mut dice = Dice(seed * 7919 + 17);
            dice.shake();
            for _ in 0..60 {
                let mut branch = |hop: u64| 10 * (hop + 1) + (1..ways).find(|_| dice.chance(100 / ways)).unwrap_or(0);
                let middle: Vec<_> = (0..hops).map(|hop| branch(hop).to_string()).collect();
                f.show(1, &format!("1 {} D", middle.join(" ")));
            }
            if !f.changes.is_empty() {
                mistaken.push((hops, ways, seed));
            }
        }
    }
    assert!(mistaken.len() <= 30, "báo nhầm {} trong 3000 lần chạy", mistaken.len());
}

/// Hai nhánh dài ngắn khác nhau thì đích cũng lúc gần lúc xa.
#[test]
fn balancing_over_branches_of_different_length_is_almost_never_a_change() {
    let mut mistaken = 0;
    for seed in 0..500 {
        let mut f = Feed::new();
        let mut dice = Dice(seed * 104_729 + 5);
        dice.shake();
        for _ in 0..60 {
            let mut words = vec!["1"];
            for (short, long) in [("2", "7"), ("3", "8"), ("D", "9"), ("D", "D")] {
                words.push(if dice.chance(50) { short } else { long });
                if words.last() == Some(&"D") {
                    break;
                }
            }
            f.show(1, &words.join(" "));
        }
        mistaken += usize::from(!f.changes.is_empty());
    }
    assert!(mistaken <= 5, "báo nhầm {mistaken} trong 500 lần chạy");
}

#[test]
fn change_right_after_the_start_needs_ten_rounds() {
    let mut f = Feed::new();
    f.show(4, "1 2 3 D").show(9, "1 7 3 D");
    assert_eq!(f.changes, NONE, "mới biết hop này được vài vòng, có thể chỉ là chia tải");
    f.show(1, "1 7 3 D");
    assert_eq!(f.changes, [5_000]);
}

/// Hop chia tải có thêm nhánh thứ ba thì phải đợi lâu, nhưng hop khác đang ổn định mà đổi thì vẫn báo ngay.
#[test]
fn one_steady_hop_is_enough_to_tell() {
    let mut f = Feed::new();
    for _ in 0..10 {
        f.show(1, "1 2 3 D").show(1, "1 7 3 D");
    }
    f.show(3, "1 8 3 D");
    assert_eq!(f.changes, NONE);
    f.show(1, "1 2 3 D").show(3, "1 9 4 D");
    assert_eq!(f.changes, [25_000]);
}

#[test]
fn alternates_are_remembered_after_a_restart() {
    let mut f = Feed::from(Some("1 2|7 3 D"));
    f.show(20, "1 7 3 D");
    assert_eq!(f.changes, NONE);
    assert_eq!(f.route(), route("1 2|7 3 D"));
}
