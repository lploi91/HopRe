#!/bin/bash
# Đưa chương trình vào menu ứng dụng của người đang dùng máy. Không cần sudo.
# Gỡ bằng `scripts/install.sh --remove`; lịch sử đo vẫn được giữ lại.
set -eu
cd "$(dirname "$0")/.."

id=hopre
data="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin/$id"
icon="$data/icons/hicolor/scalable/apps/$id.svg"
entry="$data/applications/$id.desktop"

# Trước bản 0.7.0 chương trình mang tên khác. Gỡ bản đó để menu không có hai mục; dữ liệu của nó được giữ lại.
old=pingplotter-advanced
remove_old() {
  rm -f "$HOME/.local/bin/$old" "$data/icons/hicolor/scalable/apps/$old.svg" "$data/applications/$old.desktop"
}

if [ "${1:-}" = --remove ]; then
  rm -f "$bin" "$icon" "$entry"
  remove_old
  echo "Đã gỡ. Lịch sử đo vẫn còn ở $data/$id"
  exit
fi

command -v cargo > /dev/null || . "$HOME/.cargo/env"
cargo build --release
install -Dm755 "target/release/$id" "$bin"
install -Dm644 assets/icon.svg "$icon"
mkdir -p "$(dirname "$entry")"
cat > "$entry" << EOF
[Desktop Entry]
Type=Application
Name=HopRe
Comment=Theo dõi traceroute tới nhiều đích và so sánh khi đường đi thay đổi
Exec="$bin"
Icon=$id
Categories=Network;Monitor;
Keywords=ping;traceroute;mạng;độ trễ;
StartupNotify=false
StartupWMClass=$id
EOF
remove_old
echo "Xong. Tìm “HopRe” trong menu ứng dụng để mở."
