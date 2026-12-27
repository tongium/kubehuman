# Spec: live updates

From: [intent.md](./intent.md). Status: draft for product owner review. Built. Extends [../spec.md](../spec.md) and [../browse/spec.md](../browse/spec.md); their rules still apply.

## Requirements

### What is live
- **LU1.** While a page is visible, the lists it shows update by themselves: objects appear, change and go within about a second of the cluster reporting it.

  | Page | Live |
  |---|---|
  | Browse pages (B1), Built-in and custom types | the page's kind, its child kind, and the kind of an object opened by a link (B11) |
  | Top pods | pods |
  | ConfigMaps | ConfigMaps, and the workloads for Used by |
  | Search | every snapshot kind except Secrets; results follow within about 2 seconds |

- **LU2.** Not live, so they load as today (Refresh, auto-refresh):
  - **Secrets**, on every page. A watch would stream secret values into memory continuously.
  - Usage metrics, volume disk usage and the pods in a Node's Usage tab.
  - Any kind whose API has no `watch`.
- **LU3.** Only the visible page is live. Its updates stop when the user leaves the page, changes context or namespace scope, closes the window with Keep in Dock on, or turns Live off. Coming back catches up with what was missed, reloading the list only if the cluster no longer has that history.
- **LU4.** **Live updates** in Settings, on by default, turns this off. Reset settings turns it on again.

### On screen
- **LU5.** The bottom bar shows the visible page's state beside the update time (R15):

  | State | Shown |
  |---|---|
  | Live | `Live`; the time is the cluster's latest news for the page, at least about once a minute |
  | Connection lost | `Reconnecting…` in the warn colour; the time stays at the last known current moment |
  | Some of the page can't be live (a refused list, or usage or Secrets: LU2) | `Partly live`; hover says what and why |
  | None can | no `Live`; hovering the time says why |
  | Turned off | as today |

- **LU6.** An update keeps the scroll position, expanded rows, the open object and its tab. A text selection (R17) stays unless its own text changed. The YAML tab updates in place. Ages keep counting.
- **LU7.** If the open object is deleted, its detail stays, marked **Deleted**, with its actions disabled, until the user opens something else. Not for a Secret, which isn't live.
- **LU8.** An open editor or confirm dialog never changes, even if its key or object is deleted. Saving over a newer version still fails as in [M6](../manage/spec.md).

### When it can't be live
- **LU9.** `watch` is a separate permission from `list`. A 403 on it leaves the loaded list on screen and falls back to Refresh and auto-refresh for that list. It isn't retried until the next Refresh or context switch.
- **LU10.** After a lost connection the app retries by itself, waiting 1s and doubling to 30s, with jitter. After the Mac wakes from sleep it reconnects at once.
- **LU11.** At most 30 watches run at once. A page that would need more (several namespaces × several kinds) isn't live, and says so (LU5).

### Refresh
- **LU12.** Refresh and ⌘R work as in B12 and restart the page's watches. Auto-refresh (R15) reloads only what isn't live.

## Design
- **Watch** (`kh-kube::watch`): on the tokio runtime, with `Api::watch` from the pinned `kube`. No new dependency.
  - A list returns its `resourceVersion`, and the watch starts from it, so nothing between the two is missed. One watch per kind, or per kind and namespace for a selected scope or the R14 fallback.
  - Bookmarks are requested, to keep the resume point recent. 410 Gone → list again, swapped in as B8 does.
  - Uses the clients with no read timeout (as logs do): the normal 60s one would cut a quiet watch. Each watch asks the server to end after 290s, then resumes. If it's still open 5s after that, the connection counts as dead.
  - It refuses core `secrets`, as the browse list does (B4).
  - Dropping the receiver stops the watch.
- **Apply** (`kh-core::live`): a pure function that applies added, changed and deleted objects to a sorted list by namespace and name. Unit-tested, including repeated events.
- **Batching:** each watch passes on its events at most every 250ms, so a busy cluster doesn't redraw per event. The search reruns at most once a second, off the UI thread, and only if something the snapshot keeps changed.
- **Stale results:** events carry the list's generation (browse → Design), so events from an older load are dropped.
- **Sleep:** the one-second ticker sees the wall clock jump by more than 30s and restarts the watches.
- **Snapshot:** non-secret kinds get the same list-then-watch, converted to the snapshot's slim records. A fetch can leave kinds out and keep what's loaded: auto-refresh leaves out the live ones (LU12), and a 410 fetches only the expired kinds, never Secrets.
- **Tests:** `kh-kube` tests drive a mock API server through: resume, 410, 403, an unsupported kind, a dropped connection, a silent one, and Secrets refused.

## How each intent constraint is met
| Constraint | How |
|---|---|
| RBAC | Same client and identity. A 403 falls back to today's behaviour (LU9). |
| Secrets | Never watched (LU2); the backend refuses them. |
| Low load | Visible page only (LU3), a cap (LU11), resume instead of re-list, backoff (LU10). |
| Always clear if current | LU5. |
| No disturbance | LU6–LU8. |

## Areas of concern
1. **On by default:** each user holds open connections while a page is visible. Refresh loads less often in return. *Product owner to confirm.*
2. **The caps and timings** (30 watches, 250ms, 1s) are first guesses. Check them on a large cluster before release.

## Out of scope
- Highlighting what changed, change history and notifications.
- Live usage metrics.
- Replacing the rollout watch's polling ([RW2](../rollout-watch/spec.md)); it also runs when the object's page isn't visible.
