# AGENTS.md

kubehuman is a Kubernetes desktop viewer for humans, with guarded editing, built with Rust and GPUI.

## Read first
- `intent/intent.md`: what is wanted and why. Written by humans. Don't change it unless asked.
- `intent/spec.md`: requirements (R#) and design. Code must trace to an R#.

## Workflow
intent → spec → plan → code.
- If a change isn't covered by the spec, update the spec first, or ask.
- Each new feature gets its own `intent/<feature>/intent.md` + `spec.md`.

## Hard rules
- **Guarded writes:**
  - The API is read with `get`/`list`, and `watch` for the visible page only, never on Secrets ([live updates](intent/live-updates/spec.md)). Writes (`replace`, `patch`, and `create` of a Job for Run now) are made only from an explicit Save or action confirmed in a dialog that names the target ([manage](intent/manage/spec.md)).
  - A shell (`pods/exec`) opens only after a dialog that names the context, pod and container ([exec](intent/exec/spec.md)).
  - A port forward (`pods/portforward`) changes no object: it starts only from an explicit Start and binds `127.0.0.1` only ([port-forward](intent/port-forward/spec.md)).
  - The kubeconfig is written only on an explicit pick or delete of a context, atomically, following kubectl's file rules.
- **Secrets:**
  - Never log, print, persist or `Debug`-format secret values.
  - Wrap them in `secrecy` types.
  - Mask them by default.
- Only the `kubehuman` crate depends on GPUI. `kh-core` and `kh-kube` stay UI-free and testable.
- Kubernetes I/O runs on the tokio thread, never on the GPUI foreground.

## Code
- `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test` must pass.
- Keep dependencies pinned. GPUI is pinned to an exact version or git revision.

## Writing docs
- **Concise.** Use bullets and tables, not prose. Cut anything a reader doesn't need to act.
- Each fact lives in one place. Link to it instead of repeating it.
- Intent describes the problem, never the solution. Design belongs in the spec.
- Update docs in the same change as the code they describe.
