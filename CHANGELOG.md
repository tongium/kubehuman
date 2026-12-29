# Changelog

What changed for users in each release, newest first.

## v0.9.0 (2026-12-29)

### Added
- **Helm page**, under Others: each release's status, chart, versions and values, without the `helm` command. Values are masked until you reveal them.
- **Events** in every object's Summary: why a Pod is Pending or failing, without `kubectl describe`.
- **History and Roll back** in a Deployment's Summary. The confirm shows the images that come back and the current ones.
- **Indent guides** in the YAML and JSON editors: vertical lines show the nesting, with the block around the cursor highlighted.
- **Suspend and Resume** a CronJob, from its detail header.
- **Scale** a Deployment or StatefulSet, from its detail header. The confirm warns when an autoscaler can change the count again, or when 0 stops every pod. It's refused if the count changed in the meantime. The Summary then follows the pods live.

## v0.8.0 (2026-12-29)

### Added
- **Full-size editor for long values.** Editing a ConfigMap or Secret value over 12 lines or 500 characters opens a full-size editor with line numbers. For shorter values and new keys, **Full size** under the editor does the same.
- **Syntax colours** when the value being edited is JSON or YAML, going by the key's extension or the content.
- **Page Up and Page Down** in the value and YAML editors.

### Fixed
- Drag-selecting past the edge of an editor now scrolls it.

## v0.7.0 (2026-12-28)

### Added
- **Live updates.** The open page follows the cluster: objects appear, change and go within about a second, without a refresh.
  - **Where:** the browse pages, built-in and custom types, and the pods in Top pods. ConfigMaps, Search, usage metrics and volume disk usage still load with Refresh or auto-refresh.
  - **Secrets** are never watched.
  - **Status:** the bottom bar shows `Live`, `Partly live` (hover for the reason) or `Reconnecting…`.
  - **Your place is kept:** scroll position, expanded rows, the open object and its tab stay as they are. An open editor or confirm dialog never changes.
  - **Deleted objects:** if the open object is deleted, its detail stays on screen, marked **Deleted**, with its actions off.
  - **Lost connections** are retried automatically, and at once after the Mac wakes from sleep.
  - **No `watch` permission:** the list still loads, and updates with Refresh or auto-refresh.
  - **Setting:** Settings → Live updates turns it off. It's on by default.

### Changed
- Auto-refresh reloads only what isn't live.

### Fixed
- Editing a ConfigMap or Secret value with long lines: Save and the vertical scrollbar no longer run off the right edge. Long lines scroll sideways inside the editor.
- The mouse wheel over a long value scrolls the editor first, and the page only past the first or last line. Before, both moved together.

## v0.6.0 (2026-12-25)

### Added
- **Port forward.** Start one to a Pod or Service from its Commands tab. It binds to `127.0.0.1` only.
- **Shell.** Open a shell in a container from a Pod's Commands tab, in a built-in terminal, after a confirm that names the context, pod and container.
- **Sessions panel.** Running shells and port forwards are listed on the right, where you can stop them. A top-bar button shows or hides it.
- **Change a container image** from the Summary of a Deployment, StatefulSet or CronJob. The confirm shows both images, and the change is refused if the image changed in the meantime.
- **Rollout watch.** After a restart or an image change, the Summary of the Deployment or StatefulSet follows the rollout live, pod by pod.

### Changed
- Text fields scroll sideways to keep the cursor in view.

## v0.5.0 (2026-12-17)

### Added
- **Menu bar icon** to switch context, open the window and quit.

## v0.4.0 (2026-12-16)

The first version that can change things in the cluster. Every change asks for a confirm that names the target.

### Added
- **Edit YAML** of Deployments, StatefulSets, HorizontalPodAutoscalers, Services and CronJobs, with syntax colours and line numbers.
- **Add, edit and delete keys** of ConfigMaps and Secrets.
- **Restart** a Deployment or StatefulSet.
- **Run now** for a CronJob.
- **Delete a context** from the context picker.
- **View logs** on a Job.

### Changed
- Picking a context also switches `kubectl` to it.
- Commands leave out `--context` when `kubectl` is on the same context.

## v0.3.4 (2026-12-15)

### Added
- The bottom bar warns when `kubectl` is on a different context. Clicking it copies the command to switch.

## v0.3.3 (2026-12-14)

### Changed
- The sideways scrollbar of a long value stays at the bottom edge of the pane while the value runs past it.
- Selecting text by dragging scrolls when the mouse nears an edge.
- The YAML tab scrolls sideways.

## v0.3.2 (2026-12-14)

### Added
- A sideways scrollbar under long ConfigMap and Secret values.

## v0.3.1 (2026-12-14)

### Changed
- ConfigMap and Secret values scroll sideways instead of wrapping.

## v0.3.0 (2026-12-13)

### Added
- **Jobs page** (⇧⌘J) for Jobs that no CronJob started. Job and DaemonSet rows expand to their Pods.
- **Built-in page** (⇧⌘B) with 21 more built-in kinds, which can be pinned to the sidebar.
- **Nodes:** the node pool, also matched by the filter; status as a dot with the full text on hover; memory in readable units.
- Copy button on the YAML tab.
- Spinners while kinds load, and a sidebar warning when Secrets aren't loaded for all namespaces.

### Changed
- The app opens on ConfigMaps.
- Refresh (⌘R) reloads every page except Built-in and Custom resources.

## v0.2.1 (2026-12-12)

### Changed
- Homebrew installs a prebuilt app on Apple silicon Macs with macOS 15 or later, instead of compiling it.

## v0.2.0 (2026-12-12)

### Added
- **Commands tab** on Pods and Services, with `kubectl exec` and `port-forward` commands to copy.

### Changed
- Long Used by lists expand with "N more" and collapse with "Show less".

## v0.1.7 (2026-12-12)

### Added
- Pin a custom resource type to the sidebar with its star, saved per context.
- Logs can show the newest line first.

### Changed
- Sort by clicking column titles on Nodes, Usage, Top pods, Volumes and the CronJob timeline.
- Tabs are underlined, and logs use icon buttons for Follow and order.
- Used by shows the first 2 workloads, then a toggle for the rest.

## v0.1.6 (2026-12-12)

### Added
- **Back and Forward** (⌘[ and ⌘]) through links followed in the detail pane.
- Services expand to the Pods they select, and their Summary links to those Pods and their Deployments and StatefulSets.
- "Load" beside the Search page's warning loads the Secrets that were skipped.

### Changed
- A linked resource that can't be shown says why: not loaded, no access, loading or not found.
- Warnings show an alert icon.

### Fixed
- The log time column no longer wraps into the next row.

## v0.1.5 (2026-12-12)

### Fixed
- Long names, labels and key names wrap instead of being cut off. The status chip and Usage pod rows show their full text on hover.

## v0.1.4 (2026-12-12)

### Added
- Select and copy the name, namespace, age, API version, labels and key names in the detail pane.

### Changed
- The Copy name icon sits right after the name.

## v0.1.3 (2026-12-11)

### Added
- **Search by resource name.**
- A scrollbar in Settings.

### Fixed
- Dragging in the search field selects text instead of moving the window.
- Sheets shrink to fit a small window.

## v0.1.2 (2026-12-11)

### Added
- Settings: keep the app in the Dock when the window closes, clear cached data, and reset settings.

### Fixed
- The Settings sheet scrolls, so its footer stays visible.

## v0.1.1 (2026-12-11)

### Changed
- Closing the window quits the app.

### Fixed
- Following the logs of a quiet container stops when you leave them, instead of keeping the connection open.

## v0.1.0 (2026-12-11)

The first release: a read-only Kubernetes viewer for macOS.

### Added
- **Contexts and namespaces.** Switch context, and show one, several or all namespaces.
- **Secrets**, masked by default. Reveal one key at a time, or copy a value without revealing it.
- **Search** ConfigMaps, Secret keys and env vars, and see which workloads use each result. Searching Secret values is off by default.
- **Find by IP** for Pods, Services and Nodes.
- **Browse** workloads, Services, Nodes and custom resources, with a Summary and YAML for each.
- **Pod logs** with follow, previous run, filters, readable JSON lines and a line inspector.
- **CPU and memory usage** for Nodes and Pods, and a Top pods page. Needs metrics-server.
- **Volumes page** showing how full each claim is.
- **CronJob analytics:** runs per hour, a timeline, and a runs table with CSV export.
- **Job durations.**
- **Cluster info** (⌘I) with the API server and Kubernetes version.
- **Keyboard navigation**, Go and Help menus, and a list of shortcuts (⌘/).
- **Settings** (⌘,) for auto-refresh, clearing the clipboard and column widths.
- **Install with Homebrew**, or build from source.
