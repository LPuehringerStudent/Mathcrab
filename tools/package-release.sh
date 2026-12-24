#!/usr/bin/env bash
# Package the release binaries for one target into an archive plus a SHA-256 file.
#
# Usage: tools/package-release.sh <version> <target-triple> [bin-dir] [out-dir]
#
#   version        Release version without the leading "v" (e.g. 0.1.0).
#   target-triple  Rust target the binaries were built for (e.g. x86_64-unknown-linux-gnu).
#   bin-dir        Directory holding the built `mathcrab` and `mathcrab-app` binaries
#                  (default: target/release).
#   out-dir        Where the archive and checksum are written (default: dist).
#
# Build first with:
#   cargo build --release --locked -p mathcrab-cli -p mathcrab-app
#
# Windows targets produce a .zip (needs `7z` or `zip`); all others a .tar.gz.
# Run from the repository root. Used by .github/workflows/release.yml.
set -euo pipefail

if [[ $# -lt 2 || $# -gt 4 ]]; then
    sed -n '2,15p' "$0" >&2
    exit 2
fi

version=$1
target=$2
bin_dir=${3:-target/release}
out_dir=${4:-dist}

exe=""
case "$target" in
    *windows*) exe=".exe" ;;
esac

name="mathcrab-${version}-${target}"
stage_root=$(mktemp -d)
trap 'rm -rf "$stage_root"' EXIT
stage="$stage_root/$name"
mkdir -p "$stage/licenses" "$stage/examples" "$out_dir"

for bin in mathcrab mathcrab-app; do
    src="$bin_dir/$bin$exe"
    if [[ ! -f "$src" ]]; then
        echo "error: missing binary $src (build with --release first)" >&2
        exit 1
    fi
    cp "$src" "$stage/"
done

cp README.md CHANGELOG.md LICENSE-MIT LICENSE-APACHE "$stage/"
cp crates/mathcrab-app/assets/fonts/Inter-OFL.txt "$stage/licenses/Inter-OFL.txt"
cp crates/mathcrab-app/assets/fonts/LICENSE.txt "$stage/licenses/LiberationSans-OFL.txt"
cp crates/mathcrab-app/dictionaries/en-LICENSE.txt "$stage/licenses/English-words.txt"
cp crates/mathcrab-app/dictionaries/de-LICENSE.txt "$stage/licenses/German-words-CC0.txt"
cp examples/worksheets/*.mcrab "$stage/examples/"

case "$target" in
    *linux*)
        # freedesktop integration files; see packaging/README.md for install steps.
        mkdir -p "$stage/packaging/linux/icons"
        cp packaging/README.md "$stage/packaging/"
        cp packaging/linux/*.desktop packaging/linux/*.xml "$stage/packaging/linux/"
        cp crates/mathcrab-app/assets/branding/icon/mathcrab.svg \
            crates/mathcrab-app/assets/branding/icon/mathcrab-*.png \
            "$stage/packaging/linux/icons/"
        ;;
esac

out_abs=$(cd "$out_dir" && pwd)

if [[ -n "$exe" ]]; then
    archive="$name.zip"
    rm -f "$out_abs/$archive"
    if command -v 7z >/dev/null 2>&1; then
        (cd "$stage_root" && 7z a -tzip -bd -mx=9 "$out_abs/$archive" "$name" >/dev/null)
    elif command -v zip >/dev/null 2>&1; then
        (cd "$stage_root" && zip -qr -X "$out_abs/$archive" "$name")
    else
        echo "error: need 7z or zip to build $archive" >&2
        exit 1
    fi
else
    archive="$name.tar.gz"
    chmod 755 "$stage/mathcrab" "$stage/mathcrab-app"
    if tar --version 2>/dev/null | grep -q 'GNU tar'; then
        # Stable entry order, owners and timestamps (from the commit) when GNU tar is available.
        mtime="@${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || echo 0)}"
        tar -C "$stage_root" --sort=name --owner=0 --group=0 --numeric-owner \
            --mtime="$mtime" -cf - "$name" | gzip -9n >"$out_abs/$archive"
    else
        tar -C "$stage_root" -cf - "$name" | gzip -9n >"$out_abs/$archive"
    fi
fi

if command -v sha256sum >/dev/null 2>&1; then
    (cd "$out_abs" && sha256sum "$archive" >"$archive.sha256")
else
    (cd "$out_abs" && shasum -a 256 "$archive" >"$archive.sha256")
fi

echo "$out_dir/$archive"
