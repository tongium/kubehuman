# KubeHuman

A read-only Kubernetes desktop app for macOS. Answer everyday cluster questions in seconds, without `kubectl`.

- **Read secrets:** values decoded and masked until you reveal them. Copy a value without revealing it.
- **Search config:** find a key or value across ConfigMaps, Secrets and env vars, and see which workloads use it.
- **Find by IP:** paste an IP (or part of one) to see which Pod, Service or Node it belongs to.
- **Browse resources:** workloads, config, network and more, and how they relate.
- **Find what uses the most:** CPU and memory per node, and pods ranked by usage against their requests and limits, with OOM risks flagged. Needs metrics-server.
- **Check disk space:** see how full each PersistentVolumeClaim is, fullest first, including inodes, and which pods mount it. Needs `get` on `nodes/proxy`.
- **See when CronJobs run:** CronJob analytics sums up a day (busiest 15 minutes, peak hour, runs per hour) and lists its runs with their status, exportable as CSV: real durations from kept Jobs, the average for the rest. A timeline shows every CronJob's runs; filter active or suspended, and sort by time, frequency or duration.
- **Read pod logs:** follow live, see a crashed container's previous run, and filter by text or level. JSON logs show as level, message and fields.
- **Switch cluster and namespace:** pick any context from your kubeconfig.

**Safe by design:**
- Read-only: it only reads from the API and never changes your kubeconfig or `kubectl`'s current context.
- Uses your own kubeconfig identity and permissions. Nothing is installed in the cluster.
- Secret values stay in memory only: never written to disk or logs, never sent anywhere.

## Install

### Homebrew
```sh
brew tap tongium/kubehuman https://github.com/tongium/kubehuman
brew install --HEAD kubehuman
```

- Builds from source, so it takes a few minutes. Homebrew installs Rust for the build. Needs the Xcode command-line tools (`xcode-select --install`).
- `--HEAD` builds the latest `main`. Once a release is tagged, drop `--HEAD`.
- Add the app to Launchpad, Spotlight and the Dock:
  ```sh
  ln -sf "$(brew --prefix kubehuman)/KubeHuman.app" ~/Applications/KubeHuman.app
  ```

| Task | Command |
|---|---|
| Update | `brew upgrade --fetch-HEAD kubehuman` |
| Uninstall | `brew uninstall kubehuman && rm -f ~/Applications/KubeHuman.app && brew untap tongium/kubehuman` |

### From source
Requirements:
- macOS 12 or later;
- Xcode command-line tools: `xcode-select --install`;
- Rust 1.95 or later: [rustup.rs](https://rustup.rs), or `rustup update`.

```sh
git clone https://github.com/tongium/kubehuman.git
cd kubehuman
cargo build --release -p kubehuman
```

Then either:
- run it: `./target/release/kubehuman`;
- install the app: `scripts/bundle-macos.sh target/release/kubehuman ~/Applications`, then open **KubeHuman** from Launchpad or Spotlight;
- or install the command: `cargo install --path crates/kubehuman --locked`, then run `kubehuman`.

To update: `git pull`, then build and install again.

## Use
1. Make sure `kubectl` can reach your cluster. KubeHuman reads the same kubeconfig: `KUBECONFIG`, or `~/.kube/config`.
2. Open KubeHuman. It starts on your current context and namespace.

| Shortcut | Action |
|---|---|
| ⌘1 – ⌘9, ⌘0 | Pages, in sidebar order (Nodes … Custom resources) |
| ⌘F | Search config or IPs |
| ⌘K | Switch context |
| ⇧⌘N | Choose namespaces |
| ⌘R | Refresh |
| ⌘I | Cluster info: API server and Kubernetes version |
| ⌘, | Settings |
| ⌘/ | All shortcuts (also Help → Keyboard Shortcuts) |
| Tab, ⇧Tab | Move between sidebar, list and detail |
| ↑ ↓ | Previous or next row (or page, in the sidebar) |
| ← → | Previous or next tab, in the detail |
| Return | Expand a row, or go to the detail |
| Esc | Clear the filter, close the detail, or go back |

The **Go** menu lists every page and command. **Help** has the macOS menu search.

- **Namespaces:** ⇧⌘N picks the namespaces KubeHuman shows, remembered per context. KubeHuman never edits your kubeconfig, so to change a context's default namespace, use kubectl and restart KubeHuman:
  ```sh
  kubectl config set-context --current --namespace=my-namespace
  ```
  The kubeconfig default only applies to a context you haven't picked namespaces for yet. Otherwise, pick it again with ⇧⌘N.
- Cloud logins (EKS, GKE, AKS, OIDC) work if their plugin (`aws`, `gke-gcloud-auth-plugin`, `kubelogin`…) is on your shell's `PATH`.
- Data is a snapshot. Press ⌘R to refresh, or turn on auto-refresh in Settings.
- Settings are saved in `~/Library/Application Support/kubehuman/settings.json`. Secret values are never saved.

## Contributing
See [CONTRIBUTING.md](./CONTRIBUTING.md).

## License
Apache-2.0. See [LICENSE.md](./LICENSE.md).
