# Contributing

Start with [AGENTS.md](./AGENTS.md) (workflow and hard rules), [intent](intent/intent.md) and [spec](intent/spec.md).

## Build and run
| Task | Command |
|---|---|
| Run | `cargo run -p kubehuman --release` |
| Check | `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` |
| App bundle | `scripts/bundle-macos.sh target/release/kubehuman <out-dir>` |

Requirements: macOS 12+, the Xcode command-line tools and Rust 1.95+ ([rustup.rs](https://rustup.rs)).

Install from source: `cargo build --release -p kubehuman`, then `scripts/bundle-macos.sh target/release/kubehuman ~/Applications` (the app) or `cargo install --path crates/kubehuman --locked` (the command).

## Crates
| Crate | Role |
|---|---|
| `kh-core` | Models, namespace scope, search, usage map, browse summaries and YAML. No I/O. |
| `kh-kube` | kubeconfig, cached clients, paginated typed and dynamic lists on tokio. |
| `kubehuman` | The GPUI app. |

## Dev screenshots
`--features screenshot` drives the UI through scripted states and saves PNGs to `$KH_SHOT_DIR`. Run it against a mock cluster only, with `KH_CONFIG_DIR` set to a temp dir so your settings aren't touched.

## App icon
`crates/kubehuman/assets/app-icon/`: `icon-1024.png` (set as the Dock icon at launch) and `AppIcon.icns` (used by the app bundle). Artwork generated with the grok CLI's `image_gen`, then masked to the macOS icon grid (824px tile on 1024px).

## Homebrew formula
[`Formula/kubehuman.rb`](./Formula/kubehuman.rb) installs the binary plus `KubeHuman.app`, from a prebuilt bottle or from source. This repo is its own tap. Design: [Homebrew bottles](intent/homebrew-bottles/spec.md).

To release a stable version:
1. Bump `version` in the root `Cargo.toml`, commit, then tag and push: `git tag v0.1.0 && git push origin main v0.1.0`.
2. The [Bottles workflow](.github/workflows/bottles.yml) builds bottles, attaches them to the GitHub Release and commits the updated formula to `main`. Pull afterwards.
3. Check with `brew audit --strict tongium/kubehuman/kubehuman`.

To bottle an existing tag, run the workflow by hand: `gh workflow run bottles.yml -f tag=v0.1.0`.
