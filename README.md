# kubehuman

A read-only Kubernetes desktop viewer for humans. See [intent](intent/intent.md) and [spec](intent/spec.md).

## Build and run
| Task | Command |
|---|---|
| Run | `cargo run -p kubehuman --release` |
| Check | `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` |

- Needs Rust 1.95+ and macOS with Xcode command-line tools. No Metal toolchain is needed (`runtime_shaders`).
- Uses your kubeconfig (`KUBECONFIG` or `~/.kube/config`), read-only.

## Crates
| Crate | Role |
|---|---|
| `kh-core` | Models, namespace scope, search, usage map, browse summaries and YAML. No I/O. |
| `kh-kube` | kubeconfig, cached clients, paginated typed and dynamic lists on tokio. |
| `kubehuman` | The GPUI app. |

## Dev screenshots
`--features screenshot` drives the UI through scripted states and saves PNGs to `$KH_SHOT_DIR`. Run it against a mock cluster only, with `KH_CONFIG_DIR` set to a temp dir so your settings aren't touched.

## License
Apache-2.0. See [LICENSE.md](./LICENSE.md).
