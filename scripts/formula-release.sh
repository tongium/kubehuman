#!/bin/sh
# Points Formula/kubehuman.rb at a release tag's source tarball and drops
# the old bottle block, ready for new bottles (homebrew-bottles spec).
# Usage: scripts/formula-release.sh <tag>
set -eu

if [ $# -ne 1 ]; then
    echo "usage: $0 <tag>" >&2
    exit 2
fi

tag=$1
root=$(cd "$(dirname "$0")/.." && pwd)
formula="$root/Formula/kubehuman.rb"
url="https://github.com/tongium/kubehuman/archive/refs/tags/$tag.tar.gz"
sha=$(curl -fsSL "$url" | shasum -a 256 | cut -d ' ' -f 1)

tmp=$(mktemp)
sed -e "s|^  url \".*\"$|  url \"$url\"|" \
    -e "s|^  sha256 \".*\"$|  sha256 \"$sha\"|" \
    -e '/^  bottle do$/,/^  end$/d' \
    "$formula" | cat -s > "$tmp"
cat "$tmp" > "$formula"
rm -f "$tmp"
