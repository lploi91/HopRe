#!/bin/bash
# Dựng bản Windows ngay trên Ubuntu. Kết quả là một tệp `.exe` duy nhất trong `dist/`, chép sang máy Windows là chạy.
set -eu
cd "$(dirname "$0")/.."

target=x86_64-pc-windows-gnu
if ! command -v x86_64-w64-mingw32-gcc > /dev/null; then
  echo "Thiếu trình biên dịch cho Windows. Cài bằng lệnh: sudo apt install gcc-mingw-w64-x86-64"
  exit 1
fi
command -v cargo > /dev/null || . "$HOME/.cargo/env"
rustup target add "$target"
# Tệp chạy có ghi đường dẫn mã nguồn để báo lỗi. Rút gọn thư mục home, vì trong đó có tên đăng nhập của người dựng.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"
cargo build --release --target "$target"
# Bảng ký hiệu cũng ghi đường dẫn mã nguồn, mà lệnh rút gọn ở trên không đụng tới. Bản trong `target` vẫn giữ nó để tra lỗi.
install -d dist
x86_64-w64-mingw32-strip -o dist/HopRe.exe "target/$target/release/hopre.exe"
chmod 644 dist/HopRe.exe
# Các thư viện đòi gửi kèm thông báo bản quyền của họ. Notepad trên Windows 7 cần ký tự xuống dòng kiểu Windows.
cat LICENSE assets/fonts/OFL.txt THIRD-PARTY.txt | sed 's/$/\r/' > dist/GIAY-PHEP.txt
echo "Xong. Chép tệp “dist/HopRe.exe” sang máy Windows rồi mở. Gửi cho người khác thì gửi kèm dist/GIAY-PHEP.txt."
