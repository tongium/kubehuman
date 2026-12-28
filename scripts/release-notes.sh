#!/bin/sh
# Prints a tag's section of CHANGELOG.md as release notes, with a link to the
# full diff (homebrew-bottles spec). Fails if the tag has no notes there.
# Usage: scripts/release-notes.sh <tag>
set -eu

if [ $# -ne 1 ]; then
    echo "usage: $0 <tag>" >&2
    exit 2
fi

root=$(cd "$(dirname "$0")/.." && pwd)
awk -v tag="$1" -v repo="https://github.com/tongium/kubehuman" '
    # The section ends at the next heading, which names the previous release.
    /^## / && found { prev = $2; exit }
    /^## / { found = ($2 == tag); next }
    found && (NF || text != "") {
        text = text $0 "\n"
        if (NF) kept = text
    }
    END {
        if (kept == "") {
            print "no notes for " tag " in CHANGELOG.md" > "/dev/stderr"
            exit 1
        }
        printf "%s", kept
        if (prev != "") print "\n**Full Changelog**: " repo "/compare/" prev "..." tag
    }
' "$root/CHANGELOG.md"
