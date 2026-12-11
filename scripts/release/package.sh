#!/bin/bash
# Build one self-contained release archive. No interpreter or checkout is shipped.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
platform="${1:-$(uname -s | tr '[:upper:]' '[:lower:]')}"
arch="${2:-$(uname -m)}"
case "$arch" in x86_64) arch=amd64 ;; aarch64) arch=arm64 ;; esac
case "$platform/$arch" in
    darwin/arm64 | darwin/amd64 | linux/arm64 | linux/amd64) ;;
    *) echo "Unsupported release platform: $platform/$arch" >&2; exit 1 ;;
esac
version="$(tr -d '[:space:]' < VERSION)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[a-z]+\.[0-9]+)?$ ]] || { echo "Invalid VERSION" >&2; exit 1; }
archive="warden-$version-$platform-$arch.tar.gz"
mkdir -p dist
staging="$(mktemp -d)"
trap 'rm -rf "$staging"' EXIT
case "$arch" in amd64) cpu=x86_64 ;; arm64) cpu=aarch64 ;; esac
case "$platform" in
    linux) target="$cpu-unknown-linux-musl" ;;
    darwin) target="$cpu-apple-darwin" ;;
esac
host="$(rustc -vV | awk '/^host:/ { print $2 }')"
builder=build
if [[ "$platform" == linux && "$host" != "$cpu-unknown-linux-"* ]]; then
    builder=zigbuild
fi
target_dir="${CARGO_TARGET_DIR:-target}"
cargo "$builder" --release --locked --target "$target" --target-dir "$target_dir"
install -m 755 "$target_dir/$target/release/warden" "$staging/warden"
cat LICENSE licenses/Ashley.txt > "$staging/LICENSE"
cp -R man completions "$staging/"
COPYFILE_DISABLE=1 tar -czf "dist/$archive" -C "$staging" warden LICENSE man completions
(
    cd dist
    if command -v sha256sum >/dev/null; then
        sha256sum "$archive" > "$archive.sha256"
    else
        shasum -a 256 "$archive" > "$archive.sha256"
    fi
)
echo "dist/$archive"
