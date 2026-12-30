#!/bin/bash
# Dựng hopre-cli cho máy chủ Linux: mỗi loại chip một tệp nén trong `dist/`. Tệp chạy không cần thư viện nào của máy.
set -eu
cd "$(dirname "$0")/.."

# SQLite và phần mã hoá viết bằng C. zig dịch được chúng cho mọi loại chip mà không cần cài thêm gì khác.
zig=${ZIG:-}
if [ -z "$zig" ]; then
  if command -v zig > /dev/null; then
    zig=zig
  elif command -v uvx > /dev/null; then
    zig="uvx --from ziglang==0.17.1 python-zig"
  else
    echo "Thiếu zig để dịch phần viết bằng C. Tải ở https://ziglang.org/download rồi thêm vào PATH."
    exit 1
  fi
fi
command -v cargo > /dev/null || . "$HOME/.cargo/env"

tools="$PWD/target/zig"
mkdir -p "$tools"
printf '#!/bin/sh\nexec %s ar "$@"\n' "$zig" > "$tools/ar"
chmod +x "$tools/ar"
targets=()
for arch in x86_64 aarch64; do
  target=$arch-unknown-linux-musl
  targets+=(--target "$target")
  # Cargo gọi tên chip theo cách của Rust, zig không hiểu, nên bỏ đi và nêu lại theo cách của zig.
  cat > "$tools/cc-$arch" << END
#!/bin/bash
args=()
for arg; do
  case \$arg in --target=*) ;; *) args+=("\$arg") ;; esac
done
exec $zig cc -target $arch-linux-musl -fno-sanitize=all "\${args[@]}"
END
  chmod +x "$tools/cc-$arch"
  export "CC_${target//-/_}=$tools/cc-$arch" "AR_${target//-/_}=$tools/ar"
done
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
# Rút gọn thư mục home trong tệp chạy, vì trong đó có tên đăng nhập của người dựng.
flags=("--remap-path-prefix=$HOME=~" -Clinker=rust-lld -Clinker-flavor=ld.lld -Clink-self-contained=yes -Cstrip=symbols)
export CARGO_ENCODED_RUSTFLAGS="$(IFS=$'\x1f'; echo "${flags[*]}")"
cargo build --release --no-default-features --features cli --bin hopre-cli "${targets[@]}"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
for arch in x86_64 aarch64; do
  name=hopre-cli-$version-linux-$arch
  folder=target/$name
  rm -rf "$folder"
  install -Dm755 "target/$arch-unknown-linux-musl/release/hopre-cli" "$folder/hopre-cli"
  install -m755 scripts/install-cli.sh "$folder/install.sh"
  cat LICENSE THIRD-PARTY.txt > "$folder/GIAY-PHEP.txt"
  chmod 644 "$folder/GIAY-PHEP.txt"
  mkdir -p dist
  tar -C target --owner=0 --group=0 --numeric-owner -czf "dist/$name.tar.gz" "$name"
  echo "Xong: dist/$name.tar.gz"
done
