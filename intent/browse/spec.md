# Spec: browse resources

From: [intent.md](./intent.md). Status: ready for product owner review. Extends [../spec.md](../spec.md); its hard rules and R1–R17 still apply.

## Requirements

### Sidebar
- **B1.** The sidebar lists kinds in sections with an icon each. Sections are separated by rules, and only Others is labelled. The list scrolls when it doesn't fit.

  | Section | Items |
  |---|---|
  | Cluster | Nodes, Top pods ([usage U6](../usage/spec.md)) |
  | Workloads | Deployments, StatefulSets, CronJobs |
  | Config | ConfigMaps, Secrets |
  | Network | Services |
| Storage | Volumes ([volumes V1](../volumes/spec.md)) |
  | Others | Custom resources |

### Lists
- **B2.** Each page lists its kind in the active namespace scope (R13), filterable by name. Rows show name, namespace (when more than one), a status and age.
  - The CronJobs list footer opens CronJob analytics ([T1](../cron-timeline/spec.md)).
- **B3.** Clicking a row opens it, expands its children and collapses other rows; the chevron toggles. Children:
  - Deployment → its Pods: the Pod's ReplicaSet owner is named `<deployment>-<pod-template-hash>`.
  - StatefulSet → its Pods, by `ownerReferences`.
  - CronJob → its Jobs, by `ownerReferences`.
  - PersistentVolumeClaim → the Pods that mount it ([V3](../volumes/spec.md)).
  - Service → the Pods its `spec.selector` matches, in its namespace. No selector (e.g. ExternalName) matches none.
- **B4.** ConfigMaps and Secrets pages use the snapshot (R5–R8, R15). Secrets are never loaded through the browse path, so they can't appear unmasked in YAML.
- **B5.** Custom resources: the list first shows installed types grouped by API group, from `customresourcedefinitions`. On 403 it falls back to API discovery. Picking a type lists its objects.
- **B5a.** A star on each type (in the type list, and beside the open type's name) pins it to the sidebar, indented under Custom resources. Clicking a pinned item opens that type's list. Click the star again to unpin. Pins are saved per context in settings.

### Detail
- **B6.** Selecting a row opens a detail pane with two tabs:
  - **Tab style:** underline tabs on the header's bottom rule. The open one has full-colour text and an accent underline; the others are muted.
  - **Summary:** a readable view per kind (table below).
  - **Long text in the detail pane:** names, field labels and key names wrap. Fixed-height text (header status, Usage pod rows) shows the full text on hover.
  - **YAML:** the full object, read-only, syntax-coloured and selectable (R17). `metadata.managedFields` is dropped.
  - Pods add **Logs** ([L1](../logs/spec.md)); Nodes and Pods add **Usage** ([U4](../usage/spec.md)); Pods and Services add **Commands** (B6b).

  | Kind | Summary |
  |---|---|
  | Node | Ready, roles, version, IPs, OS, runtime, capacity, taints, conditions |
  | Deployment, StatefulSet | ready/desired, images, strategy or service, selector, conditions |
  | CronJob | schedule, suspended, last run, active Jobs, images |
  | Job | succeeded/completions, failed, start and finish, duration |
  | Pod | kubectl-style status (e.g. CrashLoopBackOff, OOMKilled, Terminating), ready, restarts, node, IP, containers with state and last termination |
  | Service | type, cluster IP, external address, ports, selector |
  | Custom | API version, conditions if any |

  All kinds also show namespace, age, owner and labels.
- **B6b.** **Commands** lists kubectl commands to run in a terminal, each selectable with a copy button and shell-coloured (command, flags, values, ports). The app never runs them (read-only). Each has `--context <ctx>` and `-n <ns>`, shell-quoted when needed.

  | Section | Shown for | One per | Command |
  |---|---|---|---|
  | Exec | Pod | app container (not init) | `exec -it <pod> -c <container> -- sh` |
  | Port forward | Pod | TCP `containerPort` | `port-forward pod/<pod> <local>:<port>` |
  | Port forward | Service | TCP `spec.ports[].port` | `port-forward svc/<svc> <local>:<port>` |

  - **Local port:** the same number, except ports below 1024 (root-only) move to 8000 + port (80 → 8080, 443 → 8443). No two commands share a local port: a clash steps to the next free one, and ports from 1024 keep theirs. A moved port's caption says so (`→ localhost:8080`).
  - A divider separates the sections.
  - Each port is listed once. port-forward is TCP only, so UDP and SCTP ports are left out. An empty section says so.
- **B10.** A Job's duration runs from `status.startTime` to `completionTime`, or, for a failed Job, to its Failed condition's `lastTransitionTime`. A Job still running shows the time so far, marked "running". Job rows under a CronJob show it too, worded so it can't be mistaken for the age beside it: `took 2m 10s · 3h`, or `running 1m 5s · 3h`.

- **B11.** A Service's Summary has a **Selects** section: links to the Pods it selects (B3), with their status, and to the Deployments and StatefulSets that own them. A link opens that object in the detail pane and is part of the link history ([R19](../spec.md)). The object's kind loads if it isn't cached (B7).

### Loading
- **B7.** A page's kinds load when it's first opened, and stay cached per context.
- **B8.** Refresh and auto-refresh (R15) reload the snapshot and the visible page's kinds. Other cached pages are marked stale and reload when next opened. The update time (R15) is the visible page's data time.
- **B9.** A 403 on a list shows "No access" in that list. Cluster-scoped kinds (Nodes, custom resource types) have no per-namespace fallback.

## Design
- **Fetch:** `kh-kube` lists with the dynamic API (`DynamicObject`), paginated, with the R14 per-namespace fallback. It refuses core `secrets`. One `kube::Client` is cached per context.
- **Model:** `kh-core::browse` holds the raw object (JSON, without `managedFields`), the summaries, pod status, child linking and YAML (`serde-saphyr`). All are unit-tested.
- **Stale results:** each (context, kind) list has its own generation, so a refresh can't drop a list that's still loading.

## Out of scope
- Standalone Pods, Jobs and ReplicaSets pages, DaemonSets, Ingresses and other kinds not listed in B1.
- Exec and port-forward (parent intent). Pod logs: [../logs/spec.md](../logs/spec.md).
- Live watching. Carried forward from the parent spec.
