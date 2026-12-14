#!/bin/sh

set -eu

if [ "$#" -ne 1 ] || ! printf '%s\n' "$1" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+$'; then
    printf 'Usage: sh install.sh vMAJOR.MINOR.PATCH\n' >&2
    exit 2
fi
case "$1" in
    *[!v.0-9]*) printf 'Usage: sh install.sh vMAJOR.MINOR.PATCH\n' >&2; exit 2 ;;
esac

case "$(uname -s):$(uname -m)" in
    Linux:x86_64) target=x86_64-unknown-linux-gnu ;;
    Darwin:x86_64) target=x86_64-apple-darwin ;;
    Darwin:arm64) target=aarch64-apple-darwin ;;
    *) printf 'ApiWiz has no portable package for this platform.\n' >&2; exit 1 ;;
esac

version=${1#v}
archive="apiwiz-$version-$target.tar.gz"
release="https://github.com/BatchRouter/ApiWiz/releases/download/$1"
bin_dir=${XDG_BIN_HOME:-${HOME:?Set HOME or XDG_BIN_HOME}/.local/bin}
case "$bin_dir" in
    /*) ;;
    *) printf 'The installation directory must be an absolute path.\n' >&2; exit 1 ;;
esac

download() {
    curl -q --proto '=https' --proto-redir '=https' --fail --silent --show-error \
        --location --retry 3 --output "$1" "$2"
}

scratch=$(mktemp -d "${TMPDIR:-/tmp}/apiwiz-install.XXXXXXXX")
staged=
app_stage=
app_lock=
app_destination=
cleanup() {
    rm -rf "$scratch"
    if [ -n "$staged" ]; then rm -rf "$staged"; fi
    if [ -n "$app_stage" ]; then
        if [ -d "$app_stage/previous" ] && [ ! -e "$app_destination" ]; then
            if ! mv "$app_stage/previous" "$app_destination"; then
                printf 'Previous app remains at %s\n' "$app_stage/previous" >&2
                app_stage=
            fi
        fi
        if [ -n "$app_stage" ]; then rm -rf "$app_stage"; fi
    fi
    if [ -n "$app_lock" ]; then rmdir "$app_lock"; fi
}
trap cleanup 0
trap 'exit 1' HUP INT TERM
download "$scratch/SHA256SUMS" "$release/SHA256SUMS"

digest=$(awk -v archive="$archive" '$2 == archive { print $1 }' "$scratch/SHA256SUMS")
case "$digest" in
    ''|*[!0-9a-f]*) printf 'Invalid or missing checksum for %s.\n' "$archive" >&2; exit 1 ;;
esac
if [ "${#digest}" -ne 64 ]; then
    printf 'Invalid checksum for %s.\n' "$archive" >&2
    exit 1
fi

download "$scratch/$archive" "$release/$archive"
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum < "$scratch/$archive")
elif command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 < "$scratch/$archive")
else
    printf 'Install sha256sum or shasum to verify the download.\n' >&2
    exit 1
fi
if [ "${actual%% *}" != "$digest" ]; then
    printf 'Checksum mismatch for %s.\n' "$archive" >&2
    exit 1
fi

tar -xzf "$scratch/$archive" -C "$scratch"
downloaded="$scratch/apiwiz"
case "$target" in
    *-apple-darwin)
        app=ApiWiz.app
        downloaded="$scratch/$app/Contents/MacOS/apiwiz"
        codesign --verify --deep --strict "$scratch/$app"
        ;;
esac
if [ "$("$downloaded" --version)" != "apiwiz $version" ]; then
    printf 'The downloaded executable did not report apiwiz %s.\n' "$version" >&2
    exit 1
fi
mkdir -p "$bin_dir"
if [ -d "$bin_dir/apiwiz" ]; then
    printf 'The installation destination %s is a directory.\n' "$bin_dir/apiwiz" >&2
    exit 1
fi
staged=$(mktemp -d "$bin_dir/.apiwiz.XXXXXXXX")
case "$target" in
    *-apple-darwin)
        applications=${HOME:?Set HOME}/Applications
        case "$applications" in
            /*) ;;
            *) printf 'HOME must be an absolute path.\n' >&2; exit 1 ;;
        esac
        mkdir -p "$applications"
        lock="$applications/.apiwiz-install.lock"
        mkdir "$lock"
        app_lock=$lock
        app_stage=$(mktemp -d "$applications/.apiwiz.XXXXXXXX")
        app_destination="$applications/$app"
        app_binary="$app_destination/Contents/MacOS/apiwiz"
        ditto "$scratch/$app" "$app_stage/$app"
        ln -s "$app_binary" "$staged/apiwiz"
        if [ -e "$app_destination" ] || [ -L "$app_destination" ]; then
            if [ -L "$app_destination" ] || [ ! -f "$app_binary" ]; then
                printf 'Cannot replace the existing path %s.\n' "$app_destination" >&2
                exit 1
            fi
            mv "$app_destination" "$app_stage/previous"
        fi
        mv "$app_stage/$app" "$app_destination"
        printf 'Installed %s\n' "$app_destination"
        ;;
    *)
        cp "$downloaded" "$staged/apiwiz"
        chmod 755 "$staged/apiwiz"
        ;;
esac
mv -f "$staged/apiwiz" "$bin_dir/apiwiz"
printf 'Installed %s\n' "$bin_dir/apiwiz"
