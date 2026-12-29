# Spec: kubehuman v1

From: [intent.md](./intent.md). Status: ready for product owner review.

**Scope:**
- switch context;
- view and copy secrets;
- search config;
- filter by namespace.

Features: [browse](./browse/spec.md), [find by IP](./ip-search/spec.md), [find by name](./name-search/spec.md), [pod logs](./logs/spec.md), [resource usage](./usage/spec.md), [keyboard and menus](./keyboard/spec.md), [cluster info](./cluster-info/spec.md), [volumes](./volumes/spec.md), [CronJob timeline](./cron-timeline/spec.md), [Homebrew bottles](./homebrew-bottles/spec.md), [manage](./manage/spec.md), [port forward](./port-forward/spec.md), [shell](./exec/spec.md), [change image](./set-image/spec.md), [suspend and scale](./workload-actions/spec.md), [events and rollback](./diagnose/spec.md), [Helm](./helm/spec.md), [rollout watch](./rollout-watch/spec.md), [live updates](./live-updates/spec.md), [product site](./site/spec.md).

## Requirements

### Context
- **R1.** Load contexts from `KUBECONFIG` (merged) or `~/.kube/config`, and start on `current-context`.
- **R2.** A picker you can filter by typing lets the user switch context. The active context and namespace are always visible.
- **R3.** The kubeconfig file is written only when the user picks a context (it becomes `kubectl`'s current context) or deletes one: [manage M10–M11](./manage/spec.md). A mismatch made outside the app shows a warning: [kubectl-context](./kubectl-context/spec.md).
- **R4.** If a connection or login fails, show a readable error (unreachable, auth failed, plugin missing, forbidden). The app stays usable.

### Secrets
- **R5.** List secrets with name, namespace, type, number of keys and age.
- **R6.** Show values decoded from base64 and **masked**. The user reveals keys one at a time. Values re-mask when the user leaves the secret.
- **R7.** **Copy value** on each key copies the decoded value without needing to reveal it. The confirmation shows the key name only.
- **R8.** Binary values are shown as "binary, N bytes" and are copied as base64.
- **R17.** Shown values (revealed secrets, ConfigMap values, literal env values) and the detail pane's other text (name, namespace, age, apiVersion, field labels, key names) can be partly selected, one piece at a time: drag, shift-click to extend, double-click for all. ⌘C copies the selection, and secret selections use the concealed clipboard (see Design → Clipboard). Selections clear when a value re-masks or the view changes. Long lines in these values aren't wrapped or cut: each value, and the YAML tab ([browse B6](./browse/spec.md)), scrolls sideways on its own (trackpad, Shift + wheel, or a slim scrollbar under it that shows while it overflows; while the value runs past the pane's bottom, the bar sits on that edge). Drag-selecting near or past an edge scrolls the value, or the pane, that way.

### Config search
- **R9.** A case-insensitive substring search over keys and values in:
  - ConfigMaps;
  - Secret keys;
  - workload `env`/`envFrom`.
  - It starts from the search field in the top bar, which grows with the window. Typing opens the results, and Esc clears the field and returns to the previous page.
  - Filter chips limit it to All (default), ConfigMaps, Secrets or Env vars. IPs and Names: see [find by IP](./ip-search/spec.md) and [find by name](./name-search/spec.md).
- **R10.** Searching secret **values** is off by default. An explicit toggle turns it on, and matches stay masked.
- **R11.** Results are grouped by resource, with a snippet of the match. Each ConfigMap or Secret result lists the workloads that use it.
- **R11a.** A Used by list (search results, and a Secret's or ConfigMap's detail) shows the first 2 workloads, then an accent link `N more ⌄` that expands the full list. Once expanded, `Show less ⌃` collapses it again. Each list remembers whether it's open until the app quits.
- **R12.** Opening a result jumps to the matched key. Results stream in as they load.
- **R19.** Links in the detail pane (env var `→` references, Used by and Uses chips, a Service's Selects links ([B11](./browse/spec.md)), a Node's Usage pods ([U4](./usage/spec.md))) keep a history on the current page. Back and Forward (`<` `>` in the top bar, right of the search field; ⌘[ ⌘]) step through it, and dim when there's nowhere to go. Picking from the list, changing page or changing context clears it. Going back re-masks values (R6).
  - A linked resource that isn't in the snapshot keeps its header, and Back still works. It says why: secrets not loaded for all namespaces (with "Load all secrets", R16), no access, loading, or not found.

### Namespace filter
- **R13.** Scope can be all namespaces, one, or several. It defaults to the context's namespace and is remembered per context.
- **R14.** If listing namespaces is forbidden, the user can type namespace names. Namespaces the user can't read show as "no access".

### Freshness
- **R15.** Data is a snapshot cached in memory per context. A **Refresh** action re-fetches it, and the time of the last update is shown in the bottom bar as a clock icon and the time; hovering shows the full date, time and zone.
  - Auto-refresh: Off (default), 15s, 30s, 1m or 5m, set in Settings. It skips lists that are live ([LU12](./live-updates/spec.md)). When on, the bottom bar shows it.
  - A refresh keeps the current snapshot on screen and swaps in the new one when it's complete. If it fails, the old snapshot stays and "Update failed" is shown.
  - While a refresh runs, the Refresh icon spins and further refreshes (click, ⌘R, auto) are ignored. No "Updating…" text.

### Safety
- **R16.** When the scope is all namespaces, secrets aren't fetched until the user confirms ("Load all secrets" on the Secrets page, or the underlined "Load" beside the Search page's warning). Until then, the sidebar shows a warning icon beside Secrets instead of a count. Other kinds load as usual. Until the secrets arrive, the page says "Loading secrets…", not "No secrets", and the sidebar shows no count. Resolves concern 5.

### Distribution
- **R18.** Users can install it on macOS with Homebrew or build it from source, and launch it as an app (Launchpad, Spotlight, Dock) or from a terminal.

## Design
- **Stack:**
  - Rust and [GPUI](https://gpui.rs/) `=0.3.0` from crates.io, with `gpui_platform` feature `runtime_shaders` (no Xcode Metal toolchain needed). No component library: `gpui-component` targets a different GPUI fork. The text input is adapted from GPUI's `input` example;
  - `kube` and `k8s-openapi`;
  - `secrecy`/`zeroize` for in-memory secret values.
- **Crates:**
  - `kubehuman`: the GPUI app.
  - `kh-core`: models, scope and the search index.
  - `kh-kube`: the client and data fetching.

  Only `kubehuman` depends on GPUI.
- **Async:**
  - kube-rs runs on a tokio runtime in its own thread.
  - The UI sends requests over channels and awaits the replies with `cx.spawn`.
  - Each request is tagged with the context it belongs to. Results from a previous context are dropped.
- **Context switching:**
  - Each switch builds a new `kube::Client` from the in-memory kubeconfig, and writes `current-context` ([M10](./manage/spec.md)).
  - At startup the app reads `PATH` from the user's login shell, so cloud login plugins can be found when the app is opened from Finder.
- **Fetching:**
  - Only `list` and `get`, paginated, with up to 8 requests at once, plus `watch` for the visible page ([live updates](./live-updates/spec.md)). Writes: [manage](./manage/spec.md). Streams: [port forward](./port-forward/spec.md), [shell](./exec/spec.md).
  - Kinds: Namespaces (also the connection check), Secrets, ConfigMaps, Deployments, StatefulSets, DaemonSets, CronJobs, and Jobs not owned by a CronJob. Pods, Services and Nodes are kept only as slim IP records ([find by IP](./ip-search/spec.md)); full Pods are too large and are covered by their owners.
  - Workload usage comes from `env[].valueFrom`, `envFrom` and `configMap`/`secret`/`projected` volumes, matched within the same namespace.
  - A 403 on a cluster-wide list falls back to listing per namespace.
  - Secret values are wrapped in `secrecy` types as soon as they arrive.
- **Search:** an in-memory index built from the snapshot, plus a map from each ConfigMap/Secret to the workloads that use it.
- **Clipboard:**
  - Copying uses GPUI's clipboard API.
  - On macOS, copied values get the concealed-type marker so clipboard managers can skip them. This is written with AppKit directly, since GPUI's clipboard can't set it.
  - An optional auto-clear after 30s, set in Settings. **Off by default** (resolves concern 4). It only clears if nothing else was copied since.
- **Distribution (R18):**
  - The app's name is **KubeHuman** (window, menu bar, About, bundle). The binary, crate, formula and settings folder stay `kubehuman`. `build.rs` embeds a minimal Info.plist in the binary, so a bare build (`cargo run`, `target/release/kubehuman`) is named KubeHuman too.
  - `scripts/bundle-macos.sh` wraps the binary in an ad-hoc signed `KubeHuman.app` (Info.plist plus `AppIcon.icns`).
  - `Formula/kubehuman.rb`: a Homebrew formula that installs the binary and the app. The repo is its own tap. CI builds prebuilt bottles per release; without a matching bottle, brew builds from source with `cargo install --locked`. See [Homebrew bottles](./homebrew-bottles/spec.md).
- **Persistence:** only a settings file (`~/Library/Application Support/kubehuman/settings.json`), holding the namespace filter per context, the auto-clear toggle, the auto-refresh interval, column widths, the close behavior and pinned custom resource types per context ([B5a](./browse/spec.md)). It never holds values. `tracing` logs never include values.
- **Errors (R4):** exec-plugin failures show only the command name, exit status and stderr, never stdout (it carries the token).
- **UI:** top bar (drag an empty part to move the window, and double-click it to zoom, and again to restore; drags in the search field select text; context name after its last `_`; the dropdown shows full context names, and the cluster name under each when it differs (no namespace, to stay compact); namespace scope, search field, Settings and Refresh ([browse B12](./browse/spec.md)) icons); slim bottom bar (full context and cluster names, kubectl mismatch warning ([K1](./kubectl-context/spec.md)), auto-refresh when on, load state, last-update time); sidebar (kinds by section, see [browse B1](./browse/spec.md)); list pane plus detail pane; column edges drag to resize (double-click resets), widths saved in settings. Warnings (no access, failed updates, secrets not loaded, missing metrics) show an alert icon before the message, in the warn colour. Panes and the Settings sheet show, when they overflow, a slim scrollbar (5px, inset from the edge) that can be dragged. App menu: About kubehuman (native panel with the version), Settings…, Services, Quit. App icon set at launch. Closing the window quits the app, or, with **Keep in Dock** set in Settings, leaves it running; clicking the Dock icon then opens a fresh window. **Sessions panel:** while any shell or port forward runs, a panel on the right (240px; its left edge drags to resize like the other columns) lists them: SHELLS ([X8](./exec/spec.md)), then PORT FORWARDS ([P7](./port-forward/spec.md)). A top-bar button (terminal icon, left of Settings) is always there: disabled (faint, not clickable) with nothing running, accent-coloured while any session runs (the count on hover). It hides or shows the panel. The panel header's minimize icon hides it; starting a session shows it again. It closes when the last session ends. A menu bar icon switches context, opens the window and quits ([menu-bar](./menu-bar/spec.md)).
- **Settings (⌘, or the toolbar icon):** a sheet for options that rarely change: auto-refresh interval, clipboard auto-clear, reset column widths, live updates ([LU4](./live-updates/spec.md)), what closing the window does (Quit, the default, or Keep in Dock), and Reset. Esc or a click outside closes it. Frequent controls (context, namespaces, search filters, Secret values) stay in place. Light and dark follow the system. Keys and menus: see [keyboard](./keyboard/spec.md).
  - **Clear cache:** drops every context's in-memory data and cached cluster clients, re-reads the kubeconfig and reloads the current context.
  - **Reset settings:** deletes the settings file (back to defaults), then clears the cache. A second click confirms.

## How each constraint is met
| Constraint | How |
|---|---|
| Read-only (default) | Only `get`/`list`/`watch` until the user saves an edit or runs an action and confirms it; the kubeconfig changes only on pick or delete ([manage](./manage/spec.md)). A port forward changes no object and starts only from Start ([P1–P2](./port-forward/spec.md)). A shell starts only after a confirm ([X2](./exec/spec.md)). |
| User's RBAC | Credentials come from kubeconfig only, and a 403 shows as "no access". |
| Nothing in the cluster | It's a local binary. |
| Secrets safe | Values stay in memory only, wrapped in `secrecy`, masked by default and kept out of logs. |
| Responsive | Kubernetes I/O runs off the UI thread, with paginated fetches, streamed results and a cached snapshot. |

## Open questions from the intent
| Question | Answer |
|---|---|
| Form factor | Desktop app (Rust + GPUI). |
| Secret value search | Allowed, behind a toggle that's off by default, with matches masked (R10). |
| Multi-cluster search | Not in v1. Carried forward. |
| Pod logs | Added after v1: [logs/spec.md](./logs/spec.md). |
| Live updates | Snapshot plus Refresh (R15). The visible page follows changes: [live-updates/spec.md](./live-updates/spec.md). |
| Browse resources | [browse/spec.md](./browse/spec.md). |

## Areas of concern
1. **GPUI is pre-1.0 and changes often:** pin a version and keep GPUI code inside the `kubehuman` crate.
2. **Platforms:** macOS first, then Linux? *Needs a decision.* Built and tested on macOS only.
3. **Exec-plugin login:** test against EKS, GKE and OIDC clusters.
4. **Clipboard leaks a copied secret:** auto-clear is off by default, as a toggle in Settings. *Product owner to confirm.*
5. **Cluster-wide `list secrets`:** it uses memory, and it may set off audit alerts. Handled by R16.
6. **Residual plaintext:** the HTTP response body and JSON decoding briefly hold secret bytes before they're wrapped, and revealed text is copied into the UI's text layout and its event handlers. These copies aren't zeroized. The R17 selection buffer, the secret editor buffer and the patch body ([M8–M9](./manage/spec.md)) are zeroized on drop. Not zeroized: the editor's per-line text layout (re-shaped each frame and cached by GPUI), text handed to the IME, and the encoded request body inside the HTTP client.
