<p align="center">
  <img src="crates/kubehuman/assets/app-icon/icon-1024.png" width="112" alt="KubeHuman icon">
</p>

<h1 align="center">KubeHuman</h1>

<p align="center"><b>Kubernetes, made for humans.</b></p>

<p align="center">
  A fast Kubernetes viewer for macOS, with confirmed editing, built natively in Rust with <a href="https://gpui.rs">GPUI</a>.<br>
  Find any Secret, config value, IP or log line in seconds, without <code>kubectl</code>.
</p>

<p align="center">
  <img src="docs/images/secrets.gif" width="820" alt="Opening a Secret: values masked, one revealed, another copied without revealing">
</p>

## Why
- **Fast.** A native Rust app. No Electron, no browser.
- **Careful edits.** Edit the YAML of Deployments, StatefulSets, HPAs, Services and CronJobs in a highlighted editor; edit, add and delete ConfigMap and Secret keys; change a container image from the Summary to ship a release, then watch the pods roll out live; restart a Deployment or StatefulSet, or run a CronJob now. Every change asks you to confirm the context and target first. Picking a context also switches `kubectl`; the × in the context picker deletes one from your kubeconfig.
- **Port forward.** Start a port forward to a Pod or Service from its Commands tab, on `127.0.0.1`. Active forwards are listed in the Sessions panel on the right, where you can stop them.
- **Shell.** Open a shell in a container from its Commands tab, after a confirm, in a built-in terminal. Running shells are listed in the Sessions panel too.
- **Your access, nothing installed.** Uses your kubeconfig and its permissions.
- **Secrets stay in memory.** Masked by default, never written to disk or logs.

## See it work
**Ship a release.** Change an image, confirm the target, then watch the pods roll out.

<p align="center">
  <img src="docs/images/rollout.gif" width="820" alt="A Deployment rolling out a new image, one pod at a time, until all 3 pods are available">
</p>

| Shell in a container | Port forward on 127.0.0.1 |
|---|---|
| <img src="docs/images/shell.png" alt="A shell in a pod, listed in the Sessions panel"> | <img src="docs/images/port-forward.png" alt="A port forward started from the Commands tab, listed in the Sessions panel"> |

## Install
```sh
brew tap tongium/kubehuman https://github.com/tongium/kubehuman
brew trust tongium/kubehuman
brew install kubehuman
ln -sf "$(brew --prefix kubehuman)/KubeHuman.app" ~/Applications/KubeHuman.app
```

Downloads a prebuilt build on Apple silicon Macs with macOS 15 or later. Elsewhere it builds from source, which takes a few minutes and needs the Xcode command-line tools (`xcode-select --install`). The last line adds the app to Launchpad and Spotlight.

Update with `brew upgrade kubehuman`. To build it yourself, see [CONTRIBUTING.md](./CONTRIBUTING.md).

## Connect to your cluster
1. Make sure `kubectl` can reach your cluster. KubeHuman reads the same kubeconfig (`KUBECONFIG`, or `~/.kube/config`).
2. Open KubeHuman. It starts on your current context and namespace.
3. Cloud logins (EKS, GKE, AKS, OIDC) work when their plugin (`aws`, `gke-gcloud-auth-plugin`, `kubelogin`…) is on your shell's `PATH`.

## Credits
Built on [GPUI](https://gpui.rs), the UI framework from the [Zed](https://zed.dev) team, and [kube-rs](https://kube.rs).

## License
Apache-2.0. See [LICENSE.md](./LICENSE.md).
