#!/bin/bash
# Dựng bản 32 bit cho máy cũ, ngay trên Ubuntu. Tệp này chạy được từ Windows 7 tới Windows 11, máy 32 bit lẫn 64 bit.
set -eu
cd "$(dirname "$0")/.."

target=i686-win7-windows-gnu
tool=i686-w64-mingw32
result="dist/HopRe-Win7-32bit.exe"
if ! command -v $tool-gcc > /dev/null; then
  echo "Thiếu trình biên dịch cho Windows 32 bit. Cài bằng lệnh: sudo apt install gcc-mingw-w64-i686"
  exit 1
fi
command -v cargo > /dev/null || . "$HOME/.cargo/env"
# Rust không phát hành sẵn thư viện chuẩn cho Windows 7, nên dựng nó từ mã nguồn. Bản Rust ổn định chỉ cho làm việc
# đó khi có RUSTC_BOOTSTRAP.
rustup component add rust-src
export RUSTC_BOOTSTRAP=1
export CC_i686_win7_windows_gnu=$tool-gcc AR_i686_win7_windows_gnu=$tool-ar CARGO_TARGET_I686_WIN7_WINDOWS_GNU_LINKER=$tool-gcc
# Như trong build-windows.sh: đừng để tên đăng nhập của người dựng nằm trong tệp.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"
cargo build --release -Zbuild-std=std,panic_unwind --target $target
built=target/$target/release/hopre.exe

# Chỉ cần đòi một thứ mà Windows 7 không có là chương trình không mở được, và một thư viện mới có thể lặng lẽ thêm vào.
newer='api-ms-win-|combase\.dll|bcryptprimitives\.dll|shcore\.dll|WaitOnAddress|WakeByAddress|GetSystemTimePrecise|SetThreadDescription|GetDpiFor|SetProcessDpiAwareness'
if $tool-objdump -p "$built" | grep -E "$newer"; then
  echo "Tệp dựng ra đòi những thứ ở trên, mà Windows 7 không có."
  exit 1
fi
# Như trong build-windows.sh: bảng ký hiệu cũng ghi đường dẫn mã nguồn.
install -d dist
$tool-strip -o "$result" "$built"
chmod 644 "$result"
# Các thư viện đòi gửi kèm thông báo bản quyền của họ. Notepad trên Windows 7 cần ký tự xuống dòng kiểu Windows.
cat LICENSE assets/fonts/OFL.txt THIRD-PARTY.txt | sed 's/$/\r/' > dist/GIAY-PHEP.txt
echo "Xong. Chép tệp “$result” sang máy Windows rồi mở. Gửi cho người khác thì gửi kèm dist/GIAY-PHEP.txt."
