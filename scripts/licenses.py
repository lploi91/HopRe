#!/usr/bin/env python3
"""Ghi bản quyền của mọi thư viện nằm trong chương trình vào THIRD-PARTY.txt. Chạy lại mỗi khi đổi thư viện."""

import json
import re
import subprocess
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGETS = ["x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl", "x86_64-pc-windows-gnu", "i686-win7-windows-gnu"]
# Các thư viện mà thư viện chuẩn của Rust mang theo vào tệp chạy. Mã nguồn có sau khi chạy `rustup component add rust-src`.
IN_STD = re.compile(r"(addr2line|adler2|cfg-if|gimli|hashbrown|libc|memchr|miniz_oxide|object|rustc-demangle)-[0-9]")
MINGW = Path("/usr/share/doc/mingw-w64-common/copyright")
NOTICE = re.compile(r"(licen[sc]e|copying|copyright|notice|unlicense|ofl|ufl)", re.I)


def run(*command):
    return subprocess.run(command, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def used():
    """Các thư viện thật sự nằm trong tệp chạy, không tính công cụ dựng và kiểm thử."""
    names = set()
    for target in TARGETS:
        tree = run("cargo", "tree", "--locked", "-e", "normal", "--target", target, "--prefix", "none", "-f", "{p}")
        names |= {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    return names


def notices(folder):
    files = [path for path in folder.rglob("*") if path.is_file() and NOTICE.search(path.name)]
    texts = [path for path in sorted(files) if path.suffix.lower() in ("", ".txt", ".md") or path.name.count("-")]
    texts = [path for path in texts if path.suffix not in (".rs", ".py", ".c", ".h", ".json", ".toml", ".html", ".ttf")]
    return ["\n".join(line.rstrip() for line in path.read_text(errors="replace").strip().splitlines()) for path in texts]


def main():
    wanted = used()
    packages = {}
    for target in TARGETS:
        about = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target))
        packages |= {package["id"]: package for package in about["packages"]}
    packages = [about for about in packages.values() if about["source"] and (about["name"], "v" + about["version"]) in wanted]
    packages.sort(key=lambda about: (about["name"], about["version"]))
    listing, owners, bare = [], defaultdict(list), []
    for about in packages:
        label = f"{about['name']} {about['version']}"
        listing.append(f"{label}: {about['license'] or 'xem văn bản'}, {about['repository'] or 'https://crates.io/crates/' + about['name']}")
        texts = notices(Path(about["manifest_path"]).parent)
        for text in dict.fromkeys(texts):
            owners[text].append(label)
        if not texts:
            bare.append(f"{label} ({', '.join(about['authors']) or 'không ghi tác giả'})")
    rust = Path(run("rustc", "--print", "sysroot").strip())
    for name in ["MIT.txt", "Apache-2.0.txt"]:
        owners[(rust / "share/doc/rust/licenses" / name).read_text().strip()].append("Thư viện chuẩn của Rust (The Rust Project contributors)")
    for folder in sorted((rust / "lib/rustlib/src/rust/library/vendor").iterdir()):
        if IN_STD.match(folder.name):
            for text in dict.fromkeys(notices(folder)):
                owners[text].append(f"{folder.name} (trong thư viện chuẩn của Rust)")
    owners[MINGW.read_text().strip()].append("mingw-w64 (chỉ có trong bản Windows)")
    # Hai thư viện C mà tệp tĩnh của hopre-cli mang theo thay cho thư viện của máy.
    owners[(ROOT / "assets/licenses/musl.txt").read_text().strip()].append("musl (chỉ có trong hopre-cli)")
    unwind = rust / "lib/rustlib/src/rust/src/llvm-project/libunwind/LICENSE.TXT"
    owners[unwind.read_text().strip()].append("libunwind của LLVM (chỉ có trong hopre-cli)")
    rule = "=" * 80
    parts = [
        "HopRe dùng các thư viện dưới đây. Mỗi thư viện thuộc về tác giả của nó và theo giấy phép ghi bên cạnh.\n"
        "Mã nguồn của từng thư viện, kể cả thư viện theo MPL-2.0, lấy được ở địa chỉ ghi kèm và trên https://crates.io.\n"
        "SQLite, nằm trong libsqlite3-sys, thuộc phạm vi công cộng. Bản Windows còn chứa thư viện khởi động của\n"
        "mingw-w64 (https://www.mingw-w64.org) và GCC (GPL-3.0 kèm GCC Runtime Library Exception).",
        "\n".join(listing),
    ]
    if bare:
        parts.append("Các thư viện không kèm văn bản giấy phép trong gói; giấy phép của chúng ghi ở danh sách trên:\n\n" + "\n".join(bare))
    parts += [f"{', '.join(dict.fromkeys(names))}\n\n{text}" for text, names in owners.items()]
    (ROOT / "THIRD-PARTY.txt").write_text(f"\n\n{rule}\n\n".join(parts) + "\n")
    print(f"{len(packages)} thư viện, {len(owners)} văn bản, {len(bare)} thư viện không kèm văn bản")


if __name__ == "__main__":
    main()
