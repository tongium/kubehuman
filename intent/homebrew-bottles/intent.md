# Intent: Homebrew bottles

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md). Extends R18.

## Problem
- `brew install kubehuman` and `brew upgrade` compile the app and all its dependencies on the user's Mac. It takes minutes and needs the Xcode command-line tools.
- Each release takes manual steps: tarball checksum, formula edit, commit.

## Affected users
- Anyone installing or updating with Homebrew.
- The maintainer cutting a release.

## Constraints
- No Apple Developer account or notarization.
- Same tap and install commands as today.
