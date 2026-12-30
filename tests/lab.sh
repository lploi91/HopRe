#!/bin/bash
# Dựng một mạng ảo rồi chạy lệnh "$@" ở máy đầu tiên của nó, trong lúc mạng gặp chuyện theo kịch bản
# LAB_SCENARIO: `doi-duong`, `hong-gan-nha` hoặc `cong`. Với `cong`, LAB_SERVER là chương trình nghe ở đích.
#
#   máy ── r1 ──┬── a ──┬── r4 ── đích
#               └── b ──┘
#
# LAB_FAMILY=6 thì cả mạng dùng IPv6: 10.9.4.2 thành fd09:4::2.
#
# Mọi thứ nằm trong namespace riêng: không cần root, không đụng tới mạng thật, tự biến mất khi xong.
set -eu
if [ "${1:-}" != --inside ]; then
  exec unshare --user --map-root-user --net bash "$0" --inside "$@"
fi
shift

is_v6=$([ "${LAB_FAMILY:-4}" = 6 ] && echo 1 || true)
n() { [ "$is_v6" ] && echo "fd09:$1::$2" || echo "10.9.$1.$2"; }      # địa chỉ thứ $2 của nhánh $1
net() { [ "$is_v6" ] && echo "fd09:$1::/64" || echo "10.9.$1.0/24"; } # cả nhánh $1
ip="ip ${is_v6:+-6}"
size=$([ "$is_v6" ] && echo 64 || echo 24)
settings=/proc/sys/net/ipv$([ "$is_v6" ] && echo 6 || echo 4)

pids=()
trap 'kill "${pids[@]}" 2>/dev/null || true' EXIT
node() { # tên biến nhận pid của một namespace mạng mới
  unshare --net sleep 120 &
  pids+=($!)
  until [ "$(readlink /proc/$!/ns/net)" != "$(readlink /proc/self/ns/net)" ]; do sleep 0.02; done
  # Mỗi cổng mạng IPv6 mới bật phải dò xem địa chỉ có trùng không, mất một hai giây. Ở đây không cần.
  nsenter --target "$!" --net sh -c 'for f in /proc/sys/net/ipv6/conf/default/*dad*; do case $f in */accept_dad|*/dad_transmits) echo 0 > "$f";; esac; done'
  eval "$1=$!"
}
at() { local pid=$1; shift; nsenter --target "$pid" --net "$@"; }
wire() { # tên, node 1, địa chỉ 1, node 2, địa chỉ 2
  ip link add "$1-0" type veth peer name "$1-1"
  ip link set "$1-0" netns "$2"; ip link set "$1-1" netns "$4"
  at "$2" ip addr add "$3/$size" dev "$1-0"; at "$4" ip addr add "$5/$size" dev "$1-1"
  at "$2" ip link set "$1-0" up; at "$4" ip link set "$1-1" up
}
via() { # chuyển cả hai chiều sang router có cổng $1 về phía r1 và $2 về phía r4
  at "$r1" $ip route replace "$(net 4)" via "$1"
  at "$r4" $ip route replace "$(net 0)" via "$2"
}

node me; node r1; node a; node b; node r4; node goal
# Máy thật nào cũng bật `lo`; lời báo lỗi do chính máy này sinh ra đi qua đó.
at "$me" ip link set lo up
wire me "$me" "$(n 0 2)" "$r1" "$(n 0 1)"
wire ra "$r1" "$(n 1 1)" "$a" "$(n 1 2)"
wire rb "$r1" "$(n 11 1)" "$b" "$(n 11 2)"
wire a4 "$a" "$(n 2 1)" "$r4" "$(n 2 2)"
wire b4 "$b" "$(n 12 1)" "$r4" "$(n 12 2)"
wire go "$r4" "$(n 4 1)" "$goal" "$(n 4 2)"
for router in "$r1" "$a" "$b" "$r4"; do
  if [ "$is_v6" ]; then
    at "$router" sh -c 'echo 1 > /proc/sys/net/ipv6/conf/all/forwarding'
  else
    at "$router" sh -c 'echo 1 > /proc/sys/net/ipv4/ip_forward; for f in /proc/sys/net/ipv4/conf/*/rp_filter; do echo 0 > "$f"; done'
  fi
done
# r4 giữ mức mặc định của Linux là khoảng 1 trả lời mỗi giây, nên là một hop hay im lặng.
# Đích cũng bỏ mức đó, vì ở đây các cổng của nó bị thử dồn dập hơn chương trình thật nhiều.
limit=$settings/$([ "$is_v6" ] && echo icmp/ratelimit || echo icmp_ratelimit)
for node in "$r1" "$a" "$b" "$goal"; do at "$node" sh -c "echo 0 > $limit"; done
# Với IPv6, mức mặc định rộng gấp bốn cho cả một nhánh mạng, nên phải siết lại cho giống.
[ -z "$is_v6" ] || at "$r4" sh -c "echo 4000 > $limit"
at "$a" $ip route add "$(net 0)" via "$(n 1 1)"; at "$a" $ip route add "$(net 4)" via "$(n 2 2)"
at "$b" $ip route add "$(net 0)" via "$(n 11 1)"; at "$b" $ip route add "$(net 4)" via "$(n 12 2)"
at "$me" $ip route add default via "$(n 0 1)"; at "$goal" $ip route add default via "$(n 4 1)"
# Bản Linux cần socket ping. Wine thấy có loại đó thì dùng nó, mà qua nó Wine không nhận được trả lời của router;
# không có thì Wine mở socket thô.
[ -n "${LAB_WATCHER:-}" ] || at "$me" sh -c 'echo "0 0" > /proc/sys/net/ipv4/ping_group_range'
# Chỉ mất 0,3 giây thay vì 3 giây để biết là router đầu tiên không còn ở đó.
at "$me" sh -c "echo 100 > $settings/neigh/me-0/retrans_time_ms"
via "$(n 1 2)" "$(n 2 1)"

serve() { # bật chương trình nghe ở đích; pid của nó nằm trong $server
  at "$goal" "$LAB_SERVER" serve --exact --ignored --nocapture &
  server=$!
  pids+=("$server")
}
[ "$LAB_SCENARIO" != cong ] || serve

export LAB_TARGET="$(n 4 2)"
at "$me" "$@" &
watcher=$!
pids+=("$watcher")
# Không dùng `date +%3N`: bản uutils trên Ubuntu 26.04 in sai khi phần mili giây nhỏ hơn 100.
stage() { sleep "$1"; echo "STAGE $((${EPOCHREALTIME/[.,]/} / 1000)) $2"; }
# Chương trình khởi động chậm, như khi chạy qua Wine, thì cần thêm thời gian trước khi tính là bình thường.
stage "${LAB_WARMUP:-0}" binh-thuong
case "$LAB_SCENARIO" in
doi-duong)
  stage "${LAB_FIRST:-3}" doi-duong; via "$(n 11 2)" "$(n 12 1)"
  stage "${LAB_SECOND:-2}" khong-toi-duoc; at "$r1" $ip route replace unreachable "$(net 4)"
  stage 1 thong-lai; via "$(n 11 2)" "$(n 12 1)"
  stage 1 het
  ;;
hong-gan-nha)
  stage 1 router-chet; at "$r1" ip addr del "$(n 0 1)/$size" dev me-1; at "$me" $ip neigh flush dev me-0
  stage 1.5 router-song; at "$r1" ip addr add "$(n 0 1)/$size" dev me-1
  stage 1 rut-day; at "$me" ip link set me-0 down
  stage 1 cam-day; at "$me" ip link set me-0 up
  # Rút dây thì Linux bỏ luôn địa chỉ IPv6 của cổng mạng.
  [ -z "$is_v6" ] || at "$me" ip addr replace "$(n 0 2)/$size" dev me-0
  at "$me" $ip route add default via "$(n 0 1)"
  stage 1.5 het
  ;;
cong)
  stage "${LAB_STEP:-1}" tat-may-chu; kill "$server"
  stage "${LAB_STEP:-1}" bi-chan; at "$r1" $ip route replace blackhole "$(net 4)"
  stage "${LAB_STEP:-1}" khong-toi-duoc; at "$r1" $ip route replace unreachable "$(net 4)"
  stage "${LAB_STEP:-1}" mat-mang; at "$me" $ip route del default
  stage "${LAB_STEP:-1}" thong-lai; serve; via "$(n 1 2)" "$(n 2 1)"; at "$me" $ip route add default via "$(n 0 1)"
  stage "${LAB_STEP:-1}" het
  ;;
esac
# Vòng cuối còn phải đợi đủ thời gian chờ mới chốt.
sleep 2.5
kill "$watcher" 2>/dev/null || true
