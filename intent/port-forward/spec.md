# Spec: port forward

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md) and [../browse/spec.md](../browse/spec.md); their rules still apply. Changes B6b "never run" for port-forward rows only (exec stays copy-only).

## Requirements

### Start and stop
- **P1.** Each PORT FORWARD row in the Commands tab ([B6b](../browse/spec.md)) has a **Start** (play icon) button beside Copy. It starts forwarding in the app, with the row's local port. While that forward runs, the button is **Stop** and the caption ends with `· forwarding on localhost:<port>`.
- **P2.** Starting needs no confirm dialog: it changes no cluster object ([M1](../manage/spec.md) covers writes). The click itself is the explicit action.
- **P3.** The local listener binds `127.0.0.1` only. If the port is taken, it steps to the next free port (up to 100 tries) and shows the port it got.
- **P4.** **Pod:** forwards to the pod's port. **Service:** like `kubectl port-forward svc/…`, it picks one pod the Service's `spec.selector` matches (Running and Ready first, else Running) and its `targetPort` (a number, or a container port's name; none means the same as `port`). The pod is picked once, at start. A Service with no selector, or no running pod, fails with that reason.
- **P5.** Each TCP connection to the local port opens its own stream to the pod. A failed connection (pod gone, port closed) doesn't stop the forward; its error shows on the forward until the next connection succeeds.
- **P6.** A start failure (403, no pod, bind failed) shows a toast and removes the forward. 403 reads "No access to port-forward".

### Sessions panel
- **P7.** Each forward is a row in the **PORT FORWARDS** section of the Sessions panel ([spec Design → UI](../spec.md)), below SHELLS. Each row:
  - a status dot: green when listening, warn colour while starting or after a failed connection (the error on hover);
  - `localhost:<port>`, then a faint `<kind>/<name>:<port>` line, with the context name first when it isn't the active one;
  - a **Stop** (×) button.
  - Clicking the row copies `localhost:<port>`.
- **P8.** Pane keys ([keyboard](../keyboard/spec.md)) don't reach these rows, and the Go menu ([K4](../keyboard/spec.md)) doesn't list them.

### Lifetime
- **P9.** A forward keeps running across context and page switches. It belongs to the context it was started in.
- **P10.** Stop, quitting the app, closing the window (also with Keep in Dock), Clear cache or Reset settings (they swap in a fresh view) ends it: the listener closes and open connections drop. Forwards aren't saved in settings.

## Design
- **Core** (`kh-core::forward`): pure, unit-tested.
  - `service_target(svc, port) -> TargetPort` (number or name).
  - `pick_pod(pods) -> Option<&Value>`: Running and Ready first, else Running.
  - `resolve_port(pod, TargetPort) -> Option<u16>`: a named port looks up `containerPort` by name.
  - `selector(svc) -> Option<String>`: `spec.selector` as a label selector.
- **Backend** (`kh-kube::forward`): `Backend::port_forward(configs, ForwardRequest) -> ForwardHandle`.
  - Uses the streaming client (no read timeout), like logs.
  - Service: `get` the Service, `list` pods by selector.
  - Binds the listener, then per accepted connection: `Api<Pod>::portforward(pod, &[port])`, `take_stream`, `copy_bidirectional`. Connections run in a `JoinSet` owned by the listener task.
  - Events: `Listening { local, pod, remote }`, `ConnFailed(KhError)`, `ConnOk`, `Failed(KhError)`.
  - `ForwardHandle` holds the event receiver and an `AbortHandle`; dropping it aborts the task, which closes the listener and its connections.
  - Needs kube's `ws` feature and tokio `net` and `io-util`.
- **UI** (`kubehuman::forward`): `KubeHuman.forwards: Vec<Forward>`, each with its context, target, remote and local port, picked pod, last error and handle. Dropped with the view (P10).

## How each intent constraint is met
| Constraint | How |
|---|---|
| RBAC | Same client and identity. Needs `create` on `pods/portforward` (and `get services`, `list pods` for a Service); 403 shows as "No access". |
| Explicit, local only | Starts only from Start (P1); binds `127.0.0.1` (P3). |
| Traffic not kept | Bytes are copied between sockets and never logged or stored. |

## Out of scope
- UDP or SCTP ports.
- Forwarding to a pod by hand-picked port, or several ports in one forward.
- Following a Service to a new pod when the picked one goes away.
- Restoring forwards after a restart.
