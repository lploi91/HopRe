//! Nơi cất lịch sử đo, và khoá để không có hai cửa sổ cùng ghi vào đó.

use crate::{tr, trf};
use std::ffi::OsString;
use std::fs::{DirBuilder, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

/// Biến môi trường cho biết nơi cất dữ liệu của người đang dùng máy, và nơi mặc định trong thư mục home của họ.
const DATA_HOME: (&str, &str) = if cfg!(windows) { ("LOCALAPPDATA", r"AppData\Local") } else { ("XDG_DATA_HOME", ".local/share") };

pub struct Home {
    /// Tệp lịch sử đo.
    pub history: PathBuf,
    /// Hệ điều hành tự mở khoá khi chương trình tắt, kể cả khi tắt đột ngột.
    _lock: File,
}

impl Home {
    /// Tạo `dir` nếu chưa có. Chỉ chủ máy đọc được, vì trong đó có mọi nơi họ theo dõi.
    pub fn open(dir: &Path) -> Result<Self, String> {
        Self::claim(
            dir,
            tr!(
                "Chương trình đang chạy ở một cửa sổ khác. Hãy dùng cửa sổ đó.",
                "The program is already running in another window. Please use that window."
            ),
        )
    }

    /// Như [`Self::open`], nhưng tự chọn lời báo khi thư mục đang có chương trình khác dùng.
    pub fn claim(dir: &Path, taken: &str) -> Result<Self, String> {
        let broken = |error: io::Error| trf!("Không dùng được thư mục {}: {error}", "Cannot use the folder {}: {error}", dir.display());
        let mut folder = DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.recursive(true).create(dir).map_err(broken)?;
        // Không xoá trắng tệp: trên Windows, tệp đang bị cửa sổ khác khoá thì không ai được sửa.
        let lock = File::options().write(true).create(true).truncate(false).open(dir.join("lock")).map_err(broken)?;
        match lock.try_lock() {
            Ok(()) => Ok(Self { history: dir.join("history.db"), _lock: lock }),
            Err(TryLockError::WouldBlock) => Err(taken.into()),
            Err(TryLockError::Error(error)) => Err(broken(error)),
        }
    }
}

/// Tên thư mục dữ liệu, và tên của nó trước bản 0.7.0, khi chương trình còn mang tên khác.
const FOLDER: &str = "hopre";
const OLD_FOLDER: &str = "pingplotter-advanced";
/// Bản dòng lệnh dùng thư mục riêng, để hai bản chạy song song được trên một máy.
#[cfg(target_os = "linux")]
const CLI_FOLDER: &str = "hopre-cli";

/// Thư mục dữ liệu của chương trình: `~/.local/share/hopre` trên Linux,
/// `%LOCALAPPDATA%\hopre` trên Windows. `None` nếu không biết thư mục home ở đâu.
/// Lịch sử đo của bản cũ được dọn sang đây ngay lần đầu.
pub fn data_dir() -> Option<PathBuf> {
    let parent = place(std::env::var_os(DATA_HOME.0), std::env::home_dir())?;
    Some(adopt(parent.join(FOLDER), parent.join(OLD_FOLDER)))
}

/// Thư mục dữ liệu của bản dòng lệnh khi người dùng tự chạy, không qua dịch vụ.
#[cfg(target_os = "linux")]
pub fn cli_data_dir() -> Option<PathBuf> {
    Some(place(std::env::var_os(DATA_HOME.0), std::env::home_dir())?.join(CLI_FOLDER))
}

/// Đổi tên thư mục `old` thành `new` nếu lịch sử đo còn nằm ở `old`, rồi trả về thư mục cần dùng.
fn adopt(new: PathBuf, old: PathBuf) -> PathBuf {
    let has_history = |dir: &Path| dir.join("history.db").exists();
    if has_history(&new) || !has_history(&old) {
        return new;
    }
    // Bản cũ đang chạy thì để yên. Ai mở thư mục đó tiếp theo sẽ được báo là chương trình đang chạy.
    let is_free = Home::open(&old).is_ok();
    // Dọn không được, ví dụ vì phần mềm diệt virus đang giữ tệp, thì lần này dùng tạm chỗ cũ. Nếu một cửa sổ khác vừa dọn
    // xong thì `new` đã có lịch sử đo.
    if is_free && std::fs::rename(&old, &new).is_ok() || has_history(&new) { new } else { old }
}

/// Thư mục để cất các hình xuất ra, trong thư mục ảnh của người dùng.
#[cfg(feature = "gui")]
pub fn pictures_dir() -> Option<PathBuf> {
    Some(users_pictures().or_else(std::env::home_dir)?.join("HopRe"))
}

#[cfg(all(feature = "gui", not(windows)))]
use dirs::picture_dir as users_pictures;

/// Không nhờ `dirs`, vì thư viện đó làm tệp `.exe` cần `combase.dll`, mà Windows 7 không có.
#[cfg(windows)]
fn users_pictures() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::MAX_PATH;
    use windows_sys::Win32::UI::Shell::{CSIDL_MYPICTURES, SHGetFolderPathW};
    let mut path = [0; MAX_PATH as usize];
    // SAFETY: hàm này ghi nhiều nhất `MAX_PATH` ký tự, kể cả số 0 ở cuối.
    let code = unsafe { SHGetFolderPathW(std::ptr::null_mut(), CSIDL_MYPICTURES as i32, std::ptr::null_mut(), 0, path.as_mut_ptr()) };
    let length = path.iter().position(|unit| *unit == 0)?;
    (code == 0 && length > 0).then(|| OsString::from_wide(&path[..length]).into())
}

/// Nơi mọi chương trình cất dữ liệu của người đang dùng máy.
fn place(data_home: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    let chosen = data_home.map(PathBuf::from).filter(|path| path.is_absolute());
    chosen.or_else(|| Some(home?.join(DATA_HOME.1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_instance_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("chưa/có");
        let first = Home::open(&dir).unwrap();
        assert_eq!(first.history, dir.join("history.db"));
        assert!(Home::open(&dir).err().unwrap().contains("đang chạy"));
        drop(first);
        assert!(Home::open(&dir).is_ok(), "đóng cửa sổ cũ rồi thì mở lại được");
    }

    /// Trên Windows, thư mục này nằm trong hồ sơ riêng của mỗi người nên vốn đã riêng tư.
    #[cfg(unix)]
    #[test]
    fn history_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("riêng");
        let _home = Home::open(&dir).unwrap();
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn unusable_folder_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tệp");
        std::fs::write(&file, "").unwrap();
        let inside = file.join("bên-trong");
        let reason = Home::open(&inside).err().unwrap();
        assert!(reason.contains(&inside.display().to_string()), "{reason}");
    }

    #[cfg(windows)]
    #[test]
    fn pictures_go_to_the_pictures_folder_of_the_user() {
        let folder = users_pictures().unwrap();
        assert!(folder.is_dir(), "{folder:?}");
        assert!(folder.starts_with(std::env::home_dir().unwrap()), "{folder:?}");
    }

    #[cfg(windows)]
    #[test]
    fn data_goes_to_the_local_folder_of_the_user() {
        let place = |local: Option<&str>, home: Option<&str>| place(local.map(Into::into), home.map(Into::into));
        assert_eq!(place(Some(r"D:\Dữ liệu"), Some(r"C:\Users\Hoà")), Some(r"D:\Dữ liệu".into()));
        assert_eq!(place(None, Some(r"C:\Users\Hoà")), Some(r"C:\Users\Hoà\AppData\Local".into()));
        assert_eq!(place(None, None), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn data_goes_where_the_desktop_says() {
        let place = |xdg: Option<&str>, home: Option<&str>| place(xdg.map(Into::into), home.map(Into::into));
        assert_eq!(place(None, Some("/home/a")), Some("/home/a/.local/share".into()));
        assert_eq!(place(Some("/data"), Some("/home/a")), Some("/data".into()));
        assert_eq!(
            place(Some("tương/đối"), Some("/home/a")),
            Some("/home/a/.local/share".into()),
            "chuẩn XDG bảo bỏ qua đường dẫn tương đối"
        );
        assert_eq!(place(None, None), None);
    }

    /// Thư mục cũ và mới, thư mục cũ đã có lịch sử đo và mã bot.
    fn renamed() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let (new, old) = (dir.path().join(FOLDER), dir.path().join(OLD_FOLDER));
        std::fs::write(Home::open(&old).unwrap().history, "số đo cũ").unwrap();
        std::fs::write(old.join("noi-nhan.json"), "mã bot").unwrap();
        (dir, new, old)
    }

    #[test]
    fn history_of_the_old_name_moves_along() {
        let (_dir, new, old) = renamed();
        for time in ["lần đầu", "các lần sau"] {
            assert_eq!(adopt(new.clone(), old.clone()), new, "{time}");
            assert_eq!(std::fs::read_to_string(new.join("history.db")).unwrap(), "số đo cũ", "{time}");
            assert_eq!(std::fs::read_to_string(new.join("noi-nhan.json")).unwrap(), "mã bot", "{time}");
            assert!(!old.exists(), "{time}");
        }
        assert!(Home::open(&new).is_ok());
    }

    #[test]
    fn old_version_still_running_keeps_its_history() {
        let (_dir, new, old) = renamed();
        let running = Home::open(&old).unwrap();
        let chosen = adopt(new.clone(), old.clone());
        assert!(Home::open(&chosen).err().unwrap().contains("đang chạy"));
        assert!(old.join("history.db").exists() && !new.exists());
        drop(running);
        assert_eq!(adopt(new.clone(), old), new, "đóng bản cũ rồi thì dọn được");
    }

    #[test]
    fn new_history_is_never_replaced() {
        let (_dir, new, old) = renamed();
        std::fs::write(Home::open(&new).unwrap().history, "số đo mới").unwrap();
        assert_eq!(adopt(new.clone(), old.clone()), new);
        assert_eq!(std::fs::read_to_string(new.join("history.db")).unwrap(), "số đo mới");
        assert_eq!(std::fs::read_to_string(old.join("history.db")).unwrap(), "số đo cũ");
    }

    #[test]
    fn history_that_cannot_move_is_used_where_it_is() {
        let (_dir, new, old) = renamed();
        std::fs::create_dir(&new).unwrap();
        std::fs::write(new.join("của người khác"), "").unwrap();
        assert_eq!(adopt(new, old.clone()), old);
    }

    #[test]
    fn first_run_uses_the_new_name() {
        let dir = tempfile::tempdir().unwrap();
        let (new, old) = (dir.path().join(FOLDER), dir.path().join(OLD_FOLDER));
        assert_eq!(adopt(new.clone(), old), new);
        assert!(!new.exists(), "chưa mở thì chưa tạo gì");
    }
}
