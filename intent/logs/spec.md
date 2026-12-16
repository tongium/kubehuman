# Spec: pod logs

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md) and [../browse/spec.md](../browse/spec.md); their rules still apply.

## Requirements

### Viewer
- **L1.** A Pod's detail pane (B6) gets a third tab, **Logs**.
- **L2.** The toolbar starts with a **Container:** label (**Containers:** when there are several), then the Pod's containers as chips, init containers marked. It defaults to the first app container. Follow (L5) and order (L5a) are icon toggles on the right.
- **L3.** It loads the last 1,000 lines. **Load more** fetches the last 10,000. A single load is capped at 10 MB.
- **L4.** **Previous** shows the last terminated run of the container (like `kubectl logs --previous`). It's offered only when the container has restarted.
- **L5.** **Follow** (icon toggle, highlighted when on) streams new lines as they're written. Off by default. While following, the view stays at the newest end unless the user scrolls away. At most 50,000 lines are kept; older lines drop off.
- **L5a.** An **order** icon toggle flips between oldest first (default, newest at the bottom) and newest first (newest on top). Switching jumps to the newest line. The choice is kept while the same Pod stays open. Copy all keeps oldest-first order.
- **L6.** Refresh (⌘R) reloads the logs. Auto-refresh (R15) doesn't touch them.

- **L14.** A Job's detail header has **View logs** while the Job still has a pod (running, or finished but not yet deleted). It opens that pod on its Logs tab, through a link (Back returns to the Job). With several pods, a running one is picked first, else the newest. A Job opened from the CronJobs page loads the namespace's pods for this.

### Reading
- **L7.** Each line shows its time (from the API's timestamps, in local time), then the content on one line. Long lines aren't cut: the list scrolls sideways (trackpad, Shift + wheel, or the scrollbar), with time and level scrolling along. The time column fits `12-09 14:32:05` and never wraps.
- **L8.** **JSON lines:** a line that's a JSON object is shown as
  - a coloured level badge,
  - the message,
  - the other fields as dim `key=value`.

  Clicking a line opens it in an inspector under the list: pretty, syntax-coloured JSON for JSON lines, the raw text otherwise. Its top edge drags to set its height (100–640px, saved like column widths; double-click resets). In a short window it gives way so at least 120px of lines stay visible. Recognised keys:

  | Field | Keys, first match wins |
  |---|---|
  | Message | `msg`, `message`, `log`, `@message`, `event` |
  | Level | `level`, `lvl`, `severity`, `levelname`, `log.level` |
  | Time | `time`, `ts`, `timestamp`, `@timestamp`, `t` |

  If the JSON has its own time, it replaces the API's time in L7. Lines that escape bytes as `\xHH` (nginx, Kong) count as JSON too.
- **L9.** **Plain lines** are shown as they are. A level word near the start (`ERROR`, `WARN`, `INFO`, `DEBUG`, any case, also `E`/`W`/`I` klog prefixes) colours the line.
- **L10.** A filter field shows only lines containing the text (case-insensitive), with a match count. Level chips (All, Error, Warn, Info, Debug) appear when levels were detected.
- **L11.** Clicking a line selects it; ⌘C or the inspector's copy button copies it raw. Text in the inspector can be partly selected (R17). **Copy all** copies the shown lines as raw text.

### Safety
- **L12.** Logs stay in memory only, are never written to disk or the app's own logs, and are dropped when the Pod is closed or the context changes.
- **L13.** A 403 on `pods/log` shows "No access to logs". A container that hasn't started shows its waiting reason instead.

## Design
- **Fetch:** `kh-kube` adds `Backend::logs(context, namespace, pod, LogRequest)` that returns a channel of lines. It uses `GET pods/{name}/log` with `timestamps`, `tailLines`, `limitBytes`, `previous` and `container`. Follow uses the same call with `follow=true`, streamed. Dropping the receiver cancels it within 1s, even on a quiet followed log (the task checks for a dropped receiver, not only failed sends). These are `get` calls, so the app stays read-only.
- **Parse:** `kh-core::logs` turns a raw line into `LogLine { time, level, message, fields, raw }`. Detection, key lookup and levels are unit-tested.
- **Render:** only visible lines are laid out (a virtual list with one-line rows), so 50,000 lines stay smooth. That's why a line opens in the inspector instead of expanding in place.
- **Client:** logs use their own cached client without the 60s read timeout, so a quiet followed log isn't cut off.

## Out of scope
- Logs from several pods at once (a whole Deployment, or every pod of a parallel Job).
- Saving logs to a file.
- Formats other than JSON and plain text (logfmt can come later).
