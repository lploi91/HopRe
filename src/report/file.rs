//! Ghi một tệp mới vào thư mục báo cáo.

use crate::trf;
use std::fmt::Display;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// Ghi vào `folder` mà không đè lên tệp đã có. Trả về đường dẫn của tệp; ghi hỏng giữa chừng thì không để lại tệp dở.
pub fn save<E: Display>(
    folder: &Path,
    name: &str,
    ending: &str,
    write: impl FnOnce(&mut File) -> Result<(), E>,
) -> Result<PathBuf, String> {
    fs::create_dir_all(folder)
        .map_err(|error| trf!("Không tạo được thư mục {}: {error}", "Cannot create the folder {}: {error}", folder.display()))?;
    let (path, mut file) = create(folder, &harmless(name), &harmless(ending))
        .map_err(|error| trf!("Không ghi được vào {}: {error}", "Cannot write to {}: {error}", folder.display()))?;
    let written = write(&mut file);
    // Windows không cho xoá tệp còn đang mở.
    drop(file);
    written.map_err(|error| {
        let _ = fs::remove_file(&path);
        trf!("Không ghi được {}: {error}", "Cannot write {}: {error}", path.display())
    })?;
    Ok(path)
}

/// Windows không cho dùng những ký tự này trong tên tệp. Dấu gạch chéo còn đưa được tệp ra ngoài thư mục, nên đuôi tệp cũng phải
/// lọc: bản dòng lệnh nhận nó từ dịch vụ.
fn harmless(text: &str) -> String {
    text.replace(|letter: char| letter.is_control() || "<>:\"/\\|?*".contains(letter), "_")
}

/// Tạo tệp mới; tên đã có thì thêm số: `… (2).png`.
fn create(folder: &Path, name: &str, ending: &str) -> io::Result<(PathBuf, File)> {
    let mut path = folder.join(format!("{name}.{ending}"));
    let mut number = 1;
    loop {
        match File::create_new(&path) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            created => return created.map(|file| (path, file)),
        }
        path = folder.join(format!("{name} ({number}).{ending}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn nothing_is_overwritten_and_nothing_broken_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("mới");
        let write = |text: &'static str| move |file: &mut File| file.write_all(text.as_bytes());
        let first = save(&folder, "a: b", "csv", write("một")).unwrap();
        let second = save(&folder, "a: b", "csv", write("hai")).unwrap();
        assert_eq!((first.file_name().unwrap(), second.file_name().unwrap()), ("a_ b.csv".as_ref(), "a_ b (2).csv".as_ref()));
        assert_eq!(fs::read_to_string(first).unwrap(), "một");
        let broken = save(&folder, "hỏng", "csv", |file| file.write_all(b"x").and(Err(io::Error::other("đĩa đầy"))));
        assert!(broken.unwrap_err().ends_with("đĩa đầy"));
        assert_eq!(folder.read_dir().unwrap().count(), 2);
    }

    /// Bản dòng lệnh nhận tên và đuôi từ dịch vụ, mà người gõ lệnh có thể là root.
    #[test]
    fn nothing_is_written_outside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("trong").join("hai");
        for (name, ending) in
            [(".", "/../ngoai"), ("a", "b/../../ngoai"), ("../../ngoai", "html"), ("/ngoai", "html"), ("a\u{1b}[2J\n", "csv")]
        {
            let path = save(&folder, name, ending, |_| Ok::<_, io::Error>(())).unwrap();
            assert_eq!(path.parent(), Some(&*folder), "{name:?} {ending:?}");
            assert!(!path.to_string_lossy().contains(char::is_control), "{path:?}");
        }
        assert_eq!(folder.read_dir().unwrap().count(), 5);
        assert_eq!(dir.path().join("trong").read_dir().unwrap().count(), 1);
    }
}
