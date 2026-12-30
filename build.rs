//! Gắn biểu tượng và tên chương trình vào tệp `.exe`. Các hệ điều hành khác không cần bước này.

const NAME: &str = "HopRe";

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    // Thư viện này chưa biết bộ dựng cho Windows 7.
    if std::env::var("TARGET").is_ok_and(|target| target == "i686-win7-windows-gnu") {
        resource.set_windres_path("i686-w64-mingw32-windres").set_ar_path("i686-w64-mingw32-ar");
    }
    resource
        .set_icon("assets/icon.ico")
        // Task Manager gọi chương trình bằng dòng mô tả này.
        .set("FileDescription", NAME)
        .set("ProductName", NAME)
        .set("CompanyName", "lploi91")
        .set("LegalCopyright", "Tác giả: lploi91, https://github.com/lploi91")
        .compile()
        .expect("không gắn được biểu tượng vào tệp .exe; cần windres của mingw-w64, hoặc Windows SDK nếu dựng trên Windows");
}
