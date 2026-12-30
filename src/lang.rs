//! Tiếng nói của chương trình: tiếng Việt hoặc tiếng Anh, đổi được ngay trong lúc chạy.
//!
//! Hai cách viết của một câu nằm cạnh nhau, ngay chỗ dùng nó: [`tr!`](crate::tr) cho câu cố định, [`trf!`](crate::trf) cho
//! câu có phần thay đổi. Lựa chọn được nhớ trong một tệp cạnh lịch sử đo, để đọc được cả khi chưa mở được lịch sử.

use std::cell::Cell;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    Vi,
    En,
}

static IS_ENGLISH: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Tiếng riêng của luồng này, khi khác với cả chương trình.
    static OWN: Cell<Option<Lang>> = const { Cell::new(None) };
}

/// Tên tệp nhớ lựa chọn, trong thư mục dữ liệu.
const FILE: &str = "lang";

impl Lang {
    pub const ALL: [Self; 2] = [Self::Vi, Self::En];

    /// Tên viết bằng chính tiếng đó, để ai cũng nhận ra tiếng của mình.
    pub fn name(self) -> &'static str {
        match self {
            Self::Vi => "Tiếng Việt",
            Self::En => "English",
        }
    }

    /// Dạng để gõ, để ghi vào tệp, và để đặt vào trang HTML.
    pub fn code(self) -> &'static str {
        match self {
            Self::Vi => "vi",
            Self::En => "en",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|lang| lang.code() == code.trim().to_lowercase())
    }

    /// Tiếng đã chọn cho thư mục dữ liệu này. `None` nếu chưa chọn, hoặc không đọc được.
    pub fn saved(dir: &Path) -> Option<Self> {
        Self::from_code(&std::fs::read_to_string(dir.join(FILE)).ok()?)
    }

    pub fn save(self, dir: &Path) -> io::Result<()> {
        std::fs::write(dir.join(FILE), format!("{}\n", self.code()))
    }
}

/// Đang nói tiếng gì.
pub fn lang() -> Lang {
    let common = || if IS_ENGLISH.load(Ordering::Relaxed) { Lang::En } else { Lang::Vi };
    OWN.get().unwrap_or_else(common)
}

/// Đổi tiếng của cả chương trình. Gọi từ trong [`with_lang`] thì chỉ đổi ở trong đó.
pub fn set_lang(lang: Lang) {
    if OWN.get().is_some() { OWN.set(Some(lang)) } else { IS_ENGLISH.store(lang == Lang::En, Ordering::Relaxed) }
}

/// Làm một việc bằng tiếng đã nêu. Các luồng khác không bị ảnh hưởng.
pub fn with_lang<T>(lang: Lang, act: impl FnOnce() -> T) -> T {
    struct Restore(Option<Lang>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OWN.set(self.0);
        }
    }
    let _restore = Restore(OWN.replace(Some(lang)));
    act()
}

/// Chọn một trong hai cách viết: `tr!("Đóng", "Close")`.
#[macro_export]
macro_rules! tr {
    ($vi:expr, $en:expr $(,)?) => {
        match $crate::lang::lang() {
            $crate::lang::Lang::Vi => $vi,
            $crate::lang::Lang::En => $en,
        }
    };
}

/// Như `format!`, với hai mẫu dùng chung các tham số: `trf!("Mở {}", "Open {}", name)`.
#[macro_export]
macro_rules! trf {
    ($vi:literal, $en:literal $($args:tt)*) => {
        match $crate::lang::lang() {
            $crate::lang::Lang::Vi => format!($vi $($args)*),
            $crate::lang::Lang::En => format!($en $($args)*),
        }
    };
}

#[cfg(test)]
pub mod testing {
    use super::{Lang, with_lang};

    /// Nói bằng tiếng Anh, và không được sót chữ tiếng Việt nào ngoài những từ trong `allowed`.
    pub fn in_english(allowed: &[&str], tell: impl FnOnce() -> String) -> String {
        let told = with_lang(Lang::En, tell);
        let rest = allowed.iter().fold(told.clone(), |text, word| text.replace(word, ""));
        let left = rest.lines().find(|line| line.chars().any(|letter| letter.is_alphabetic() && !letter.is_ascii()));
        assert_eq!(left, None, "còn sót tiếng Việt");
        told
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_can_speak_its_own_language() {
        let name = "a.vn";
        let told = || (tr!("Mở", "Open"), trf!("Mở {name}, {}", "Open {name}, {}", 1));
        assert_eq!(told(), ("Mở", "Mở a.vn, 1".into()), "mặc định là tiếng Việt");
        with_lang(Lang::En, || {
            assert_eq!(told(), ("Open", "Open a.vn, 1".into()));
            assert_eq!(std::thread::spawn(lang).join().unwrap(), Lang::Vi, "luồng khác không bị ảnh hưởng");
            with_lang(Lang::Vi, || assert_eq!(lang(), Lang::Vi));
            assert_eq!(lang(), Lang::En);
            set_lang(Lang::Vi);
            assert_eq!(lang(), Lang::Vi);
        });
        assert_eq!(lang(), Lang::Vi);
    }

    #[test]
    fn choice_is_remembered_next_to_the_history() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Lang::saved(dir.path()), None);
        for lang in [Lang::En, Lang::Vi] {
            lang.save(dir.path()).unwrap();
            assert_eq!(Lang::saved(dir.path()), Some(lang));
        }
        std::fs::write(dir.path().join(FILE), "fr").unwrap();
        assert_eq!(Lang::saved(dir.path()), None);
    }
}
