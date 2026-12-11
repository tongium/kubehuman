<div align="center">

<img src="crates/kubehuman/assets/app-icon/icon-1024.png" width="112" alt="KubeHuman icon">

# KubeHuman

**tool for human**

Read-only Kubernetes for macOS. Answer everyday cluster questions in seconds, without `kubectl`.

</div>

<p align="center">
  <img src="docs/images/secrets.gif" width="820" alt="Opening a Secret: values masked, one revealed, another copied without revealing">
</p>

## What it answers

| Question | Where | What you get |
|---|---|---|
| What's in this Secret? | Secrets | Values decoded and masked. Reveal one, or copy without revealing. |
| Where is this key or value set? | ⌘F | Matches in ConfigMaps, Secrets and env vars, and the workloads that use them. |
| Where is this resource? | ⌘F | Part of a name: matching workloads, ConfigMaps, Secrets, Pods, Services and Nodes, with their namespace. |
| Whose IP is this? | ⌘F | Paste an IP, or part of one: the Pod, Service or Node it belongs to. |
| What's using the most? | Nodes, Top pods | Nodes: CPU and memory against allocatable. Top pods: against requests and limits, OOM risks flagged. |
| Is a disk filling up? | Volumes | PVCs fullest first, inodes included, and the pods that mount each one. |
| When do CronJobs run? | CronJobs | Analytics for a day (busiest 15 minutes, peak hour, every run and its status, CSV export) and a timeline of all CronJobs. |
| What is a pod logging? | A Pod's Logs tab | Follow live, see the previous run after a crash, filter by text or level. JSON shown as level, message and fields. |
| How do things relate? | Sidebar | Deployments to Pods, CronJobs to Jobs, Volumes to the Pods that mount them, plus custom resources. |
| Which cluster? | ⌘K | Any context in your kubeconfig. |

<table>
  <tr>
    <td width="50%"><img width="100%" src="docs/images/search.png" alt="Config search: PAYMENTS found in a ConfigMap and two Deployments, with the ConfigMap open"><br><sub><b>Search config:</b> find a key and the workloads that use it.</sub></td>
    <td width="50%"><img width="100%" src="docs/images/find-ip.png" alt="Find by IP: a partial IP matched to four Pods, one open"><br><sub><b>Find by IP:</b> part of an IP is enough.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img width="100%" src="docs/images/top-pods.png" alt="Top pods sorted by memory, one pod flagged OOM risk"><br><sub><b>Top pods:</b> ranked against requests and limits.</sub></td>
    <td width="50%"><img width="100%" src="docs/images/cronjobs.png" alt="CronJob analytics: busiest 15 minutes, peak hour, runs per hour and the list of runs"><br><sub><b>CronJobs:</b> a day of runs at a glance.</sub></td>
  </tr>
</table>

## Safe by design
- **Read-only.** It only reads from the API. It never changes your kubeconfig or `kubectl`'s current context.
- **Your identity.** It uses your kubeconfig and its permissions. Nothing is installed in the cluster.
- **Secrets stay in memory.** Never written to disk or logs, never sent anywhere.

## Install

### Homebrew
```sh
brew tap tongium/kubehuman https://github.com/tongium/kubehuman
brew trust tongium/kubehuman
brew install kubehuman
ln -sf "$(brew --prefix kubehuman)/KubeHuman.app" ~/Applications/KubeHuman.app
```

- The last line adds the app to Launchpad, Spotlight and the Dock.
- Builds from source, so it takes a few minutes. Homebrew installs Rust for the build. Needs the Xcode command-line tools (`xcode-select --install`).
- For the latest `main` instead of the release: `brew install --HEAD kubehuman`.

| Task | Command |
|---|---|
| Update | `brew update && brew upgrade kubehuman` |
| Uninstall | `brew uninstall kubehuman && rm -f ~/Applications/KubeHuman.app && brew untap tongium/kubehuman` |

### From source
Needs macOS 12+, the Xcode command-line tools and Rust 1.95+ ([rustup.rs](https://rustup.rs)).

```sh
git clone https://github.com/tongium/kubehuman.git
cd kubehuman
cargo build --release -p kubehuman
```

Then pick one:
- Run it: `./target/release/kubehuman`.
- Install the app: `scripts/bundle-macos.sh target/release/kubehuman ~/Applications`.
- Install the command: `cargo install --path crates/kubehuman --locked`.

To update: `git pull`, then build and install again.

## Use
1. Make sure `kubectl` can reach your cluster. KubeHuman reads the same kubeconfig (`KUBECONFIG`, or `~/.kube/config`).
2. Open KubeHuman. It starts on your current context and namespace.
3. Press **⌘/** for every keyboard shortcut (also **Help → Keyboard Shortcuts**).

| Topic | Notes |
|---|---|
| Namespaces | ⇧⌘N picks the namespaces to show, remembered per context. The kubeconfig default namespace applies only until you pick some; to change it, run `kubectl config set-context --current --namespace=<ns>` and restart. |
| Cloud logins | EKS, GKE, AKS and OIDC work if their plugin (`aws`, `gke-gcloud-auth-plugin`, `kubelogin`…) is on your shell's `PATH`. |
| Refresh | Data is a snapshot. ⌘R refreshes, or turn on auto-refresh in Settings. |
| Usage | Nodes and Top pods need metrics-server. |
| Disk space | Volumes needs `get` on `nodes/proxy`. |
| Settings | Saved in `~/Library/Application Support/kubehuman/settings.json`. Secret values are never saved. |
| Closing the window | Quits by default. Set **Keep in Dock** in Settings to keep it running and reopen from the Dock. |
| Reset | Settings → Reset clears cached data (and re-reads the kubeconfig), or deletes the settings file. |

## Contributing
See [CONTRIBUTING.md](./CONTRIBUTING.md).

## License
Apache-2.0. See [LICENSE.md](./LICENSE.md).
