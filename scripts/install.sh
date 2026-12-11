#!/usr/bin/env bash
set -euo pipefail

version=${FAGBREV_VERSION:-}
bin_dir=${HOME}/.local/bin
while (( $# )); do
    case "$1" in
        --version) version=${2:?--version requires a value}; shift 2 ;;
        --bin-dir) bin_dir=${2:?--bin-dir requires a directory}; shift 2 ;;
        -h|--help) echo 'Usage: install.sh [--version X.Y.Z] [--bin-dir DIR]'; exit ;;
        *) echo "Unknown option: $1" >&2; exit 2 ;;
    esac
done

case "$(uname -s):$(uname -m)" in
    Darwin:arm64) platform=macos-aarch64 ;;
    Linux:x86_64) platform=linux-x86_64 ;;
    Linux:aarch64) platform=linux-aarch64 ;;
    *) echo "Unsupported platform: $(uname -sm)" >&2; exit 1 ;;
esac

asset=fagbrev-$platform.tar.gz
base=https://github.com/LHagfoss/fagbrev-cli/releases
if [[ -n "$version" ]]; then
    version=${version#v}
    [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo 'Expected version X.Y.Z' >&2; exit 2; }
    url=$base/download/v$version
elif [[ -z "${FAGBREV_INSTALL_ARTIFACTS:-}" ]]; then
    resolved=$(curl -fsSL -o /dev/null -w '%{url_effective}' "$base/latest")
    tag=${resolved##*/}
    [[ "$resolved" == "$base/tag/$tag" && "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
        { echo 'No stable release found' >&2; exit 1; }
    url=$base/download/$tag
fi

tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
if [[ -n "${FAGBREV_INSTALL_ARTIFACTS:-}" ]]; then
    cp -- "$FAGBREV_INSTALL_ARTIFACTS/$asset" "$FAGBREV_INSTALL_ARTIFACTS/SHA256SUMS" "$tmp/"
else
    curl -fsSL "$url/$asset" -o "$tmp/$asset"
    curl -fsSL "$url/SHA256SUMS" -o "$tmp/SHA256SUMS"
fi
(
    cd "$tmp"
    awk -v asset="$asset" '$2 == asset { print; count++ } END { if (count != 1) exit 1 }' SHA256SUMS > checksum
    if command -v sha256sum >/dev/null; then
        sha256sum -c checksum
    else
        shasum -a 256 -c checksum
    fi
    tar -xzf "$asset" fagbrev
    ./fagbrev --version
)
mkdir -p -- "$bin_dir"
install -m 755 "$tmp/fagbrev" "$bin_dir/fagbrev"
echo "Installed $bin_dir/fagbrev. Add $bin_dir to PATH if needed."
