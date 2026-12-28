# Spec: Homebrew bottles

From: [intent.md](./intent.md). Status: draft for product owner review. Extends R18 in [../spec.md](../spec.md).

## Requirements
- **HB1.** On a Mac with a matching bottle, `brew install` and `brew upgrade` download a prebuilt bottle instead of compiling. Bottles: Apple silicon (arm64), macOS 15 and later. Intel: no bottle, since Homebrew dropped Intel support in September 2026 (no Rust bottle to build with).
- **HB2.** Without a matching bottle (older macOS, `--HEAD`, `--build-from-source`), the formula still builds from source.
- **HB3.** A poured bottle installs the same binary and ad-hoc signed `KubeHuman.app` as a source build. The formula's `test` passes on it.
- **HB4.** Pushing a `v*` tag is the whole release: CI builds the bottles, publishes them and updates the formula on `main`.

## Design
- **Workflow:** `.github/workflows/bottles.yml`. Runs on a `v*` tag push, or by hand with a tag (to bottle an existing release).

  | Job | Runner | Does |
  |---|---|---|
  | `bottle` | `macos-15` (matrix, for more arches later) | Tap the checkout, `brew install --build-bottle`, `brew bottle --json`, pour the bottle and run `brew test` (HB3), upload as a workflow artifact. |
  | `publish` | `macos-15` | Create the GitHub Release if missing, upload the bottles, `brew bottle --merge --write` into the formula, commit it to `main`. |

- **Formula bump:** `scripts/formula-release.sh <tag>` sets the formula's `url` and `sha256` to the tag's source tarball and drops the old `bottle do` block. Each job runs it on `main`'s formula.
- **Release notes:** `scripts/release-notes.sh <tag>` prints the tag's section of `CHANGELOG.md` on `main`, plus a link to the full diff. Without a section, CI warns and uses GitHub's generated notes. The notes of a release that already exists aren't changed.
- **Hosting:** bottles are assets of the tag's GitHub Release. `root_url` is `https://github.com/tongium/kubehuman/releases/download/<tag>`. Assets use the JSON's `filename` (one `-`), not the local `--` name. `--no-rebuild`: each tag has its own release, so the bottle rebuild number stays 0.
- **No notarization:** Homebrew doesn't quarantine formula downloads, so Gatekeeper doesn't check the app and the ad-hoc signature is enough.
- **Runners:** the oldest arm64 macOS runner. Homebrew pours an older macOS's bottle on a newer macOS, not the reverse.
- **Partial builds:** if a matrix entry fails, `publish` ships the bottles that built. That Mac builds from source (HB2).
- **Permissions:** `bottle` reads only; `publish` gets `contents: write`. Pushes made with `GITHUB_TOKEN` don't trigger workflows, so the formula commit doesn't loop.

## Out of scope
- Dropping `brew trust`: needs the formula in homebrew/core or a cask in homebrew/cask.
- Cask, Developer ID signing, notarization.
