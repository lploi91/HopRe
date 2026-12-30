#!/bin/sh
# Cài hopre-cli thành dịch vụ chạy nền, tự bật khi máy khởi động. Chạy lại để nâng cấp.
# Gỡ bằng `sudo ./install.sh --remove`; lịch sử đo vẫn được giữ lại.
set -eu
PATH="$PATH:/usr/local/sbin:/usr/sbin:/sbin"

bin=/usr/local/bin/hopre-cli
data=/var/lib/hopre
unit=/etc/systemd/system/hopre.service
script=/etc/init.d/hopre
sysctl=/etc/sysctl.d/60-hopre.conf
range=/proc/sys/net/ipv4/ping_group_range

has() { command -v "$1" > /dev/null 2>&1; }
fail() { echo "$1" >&2; exit 1; }

[ "$(uname -s)" = Linux ] || fail "Chương trình này chỉ chạy trên Linux."
[ "$(id -u)" = 0 ] || fail "Cần quyền root. Chạy lại bằng: sudo $0 $*"

if [ -d /run/systemd/system ]; then
  init=systemd
elif has rc-service && has rc-update; then
  init=openrc
else
  init=
fi

if [ "${1:-}" = --remove ]; then
  case $init in
    systemd) systemctl disable --now hopre 2> /dev/null || true ;;
    openrc) rc-service hopre stop 2> /dev/null || true; rc-update del hopre default 2> /dev/null || true ;;
  esac
  rm -f "$bin" "$unit" "$script" "$sysctl"
  [ $init != systemd ] || systemctl daemon-reload
  echo "Đã gỡ. Lịch sử đo vẫn còn ở $data"
  echo "Muốn xoá cả lịch sử và mã bot: sudo rm -r $data"
  exit
fi
[ $# = 0 ] || fail "Không hiểu “$*”. Cài: sudo $0 — Gỡ: sudo $0 --remove"

here=$(cd "$(dirname "$0")" && pwd)
[ -f "$here/hopre-cli" ] || fail "Không thấy tệp hopre-cli bên cạnh install.sh. Hãy giải nén cả gói rồi chạy lại."
"$here/hopre-cli" version > /dev/null 2>&1 ||
  fail "Gói này không chạy được trên máy này ($(uname -m)). x86_64 thì tải gói x86_64, còn aarch64 thì tải gói aarch64."

# Người dùng riêng, không đăng nhập được. Ai thuộc nhóm hopre thì điều khiển được dịch vụ mà không cần sudo.
shell=/bin/false
for path in /usr/sbin/nologin /sbin/nologin; do
  [ ! -x $path ] || { shell=$path; break; }
done
if ! grep -q '^hopre:' /etc/group; then
  if has groupadd; then groupadd --system hopre; else addgroup -S hopre; fi
fi
if ! grep -q '^hopre:' /etc/passwd; then
  if has useradd; then
    useradd --system --gid hopre --no-create-home --home-dir $data --shell $shell hopre
  else
    adduser -S -D -H -h $data -s $shell -G hopre hopre
  fi
fi
person=${SUDO_USER:-${DOAS_USER:-root}}
if [ "$person" != root ]; then
  if has usermod; then usermod -aG hopre "$person"; else addgroup "$person" hopre; fi
fi

mkdir -p $data /usr/local/bin
chown hopre:hopre $data
chmod 750 $data
# Đổi tên đè lên, vì không ghi được vào một tệp đang chạy.
cp "$here/hopre-cli" $bin.new
chmod 755 $bin.new
mv -f $bin.new $bin

# Nhân Linux chỉ cho một số nhóm gửi ping mà không cần root. Nhóm hopre chưa có trong đó thì thêm vào.
if [ -r $range ]; then
  gid=$(sed -n 's/^hopre:[^:]*:\([0-9]*\):.*/\1/p' /etc/group | head -n 1)
  # Đọc bằng cat: tệp này phải được đọc trọn một lần, còn `read` của sh thì đọc từng ký tự.
  set -- $(cat $range)
  low=$1 high=$2
  if [ "$gid" -lt "$low" ] || [ "$gid" -gt "$high" ]; then
    if [ "$low" -gt "$high" ]; then
      low=$gid high=$gid
    elif [ "$gid" -lt "$low" ]; then
      low=$gid
    else
      high=$gid
    fi
    mkdir -p /etc/sysctl.d
    echo "# HopRe cần gửi ping mà không chạy bằng root.
net.ipv4.ping_group_range = $low $high" > $sysctl
    echo "$low $high" 2> /dev/null > $range ||
      echo "Chưa mở được quyền gửi ping (máy ảo kiểu container thường khoá phần này). Đặt trên máy chủ: sysctl -w net.ipv4.ping_group_range=\"$low $high\"" >&2
  fi
fi

args="run --data $data --socket /run/hopre/hopre.sock"
case $init in
  systemd)
    cat > $unit << END
[Unit]
Description=HopRe theo dõi đường đi của mạng
Documentation=https://github.com/lploi91/hopre
Wants=network-online.target
After=network-online.target

[Service]
ExecStart=$bin $args
User=hopre
Group=hopre
RuntimeDirectory=hopre
Restart=on-failure
RestartSec=5
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=full
ProtectHome=true

[Install]
WantedBy=multi-user.target
END
    ! has restorecon || restorecon $bin $unit 2> /dev/null || true
    systemctl daemon-reload
    systemctl enable hopre 2> /dev/null
    systemctl restart hopre
    log="sudo journalctl -u hopre"
    ;;
  openrc)
    cat > $script << END
#!/sbin/openrc-run
name=HopRe
description="Theo dõi đường đi của mạng"
supervisor=supervise-daemon
command=$bin
command_args="$args"
command_user=hopre:hopre
respawn_delay=5
output_log=/var/log/hopre.log
error_log=/var/log/hopre.log

depend() {
  want net
  after net firewall
}

start_pre() {
  checkpath -d -m 0755 -o hopre:hopre /run/hopre
  checkpath -f -m 0640 -o hopre:hopre /var/log/hopre.log
}
END
    chmod 755 $script
    rc-update add hopre default > /dev/null
    rc-service hopre restart
    log="sudo cat /var/log/hopre.log"
    ;;
  *)
    echo "Đã chép hopre-cli vào $bin."
    echo "Máy này không dùng systemd hay OpenRC, nên chưa tạo được dịch vụ. Tự chạy bằng: $bin run"
    exit
    ;;
esac

# Đợi dịch vụ nhận lệnh, để lỗi thì báo ngay chứ không để tới lúc gõ lệnh đầu tiên.
tries=0
until HOPRE_SOCKET=/run/hopre/hopre.sock $bin list > /dev/null 2>&1; do
  tries=$((tries + 1))
  [ $tries -lt 10 ] || fail "Dịch vụ chưa chạy được. Xem lý do bằng: $log"
  sleep 1
done
echo "Đã cài $($bin version | head -n 1). Dịch vụ đang chạy và sẽ tự bật khi máy khởi động."
[ "$person" = root ] || echo "Đăng xuất rồi đăng nhập lại để $person dùng được lệnh mà không cần sudo."
echo "Thêm đích đầu tiên: hopre-cli add vnexpress.net"
