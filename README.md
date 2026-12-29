<p align="center">
  <img src="docs/images/icon.png" width="112" alt="KubeHuman icon">
</p>

<h1 align="center">KubeHuman</h1>

<p align="center">
  <b>Kubernetes, made for humans.</b><br>
  A fast, native Kubernetes app for macOS. Find any Secret, config value, IP or log line in seconds, without <code>kubectl</code>.<br>
  <a href="https://tongium.github.io/kubehuman/">Website</a>
</p>

<p align="center">
  <img src="docs/images/rollout.gif" width="820" alt="Changing a Deployment's image, then watching its pods roll out one at a time">
</p>

## Features
- **Fast.** Native Rust and [GPUI](https://gpui.rs). No Electron, no browser.
- **Find anything.** Search names, config values and IPs across your cluster.
- **Careful edits.** Edit YAML, ConfigMap and Secret keys, or a container image. Scale, restart or roll back a Deployment, or suspend a CronJob. Watch the rollout live. Every change confirms its context and target first.
- **Shell and port forward.** Open a shell in a container, or forward a port on `127.0.0.1`. Both are listed in the Sessions panel.
- **Helm releases.** See each one's chart, version and values, masked like Secrets.
- **Secrets stay safe.** Masked by default, kept in memory, never written to disk or logs.
- **Nothing to install in the cluster.** Uses your kubeconfig and its permissions. Picking a context also switches `kubectl`.

## Install
```sh
brew tap tongium/kubehuman https://github.com/tongium/kubehuman
brew trust tongium/kubehuman
brew install kubehuman
ln -sf "$(brew --prefix kubehuman)/KubeHuman.app" ~/Applications/KubeHuman.app
```

- Prebuilt for Apple silicon on macOS 15+. Elsewhere it builds from source (needs `xcode-select --install`).
- The last line adds the app to Launchpad and Spotlight. Update with `brew upgrade kubehuman`.

## Connect
KubeHuman reads the same kubeconfig as `kubectl` (`KUBECONFIG`, or `~/.kube/config`) and opens on your current context and namespace. Cloud logins (EKS, GKE, AKS, OIDC) work when their plugin is on your shell's `PATH`.

## Credits
Built on [GPUI](https://gpui.rs) from the [Zed](https://zed.dev) team, and [kube-rs](https://kube.rs).
