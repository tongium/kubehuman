# Spec: kubectl context mismatch

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md); its rules still apply.

## Requirements
- **K1.** When `kubectl`'s current context (the kubeconfig's `current-context`) differs from the app's context, the bottom bar shows a warning: alert icon, `kubectl: <its context>`, in the warn colour.
- **K2.** Clicking the warning copies `kubectl config use-context <app context>` (name shell-quoted). The user runs it. Picking a context in the app already sets it ([M10](../manage/spec.md)), so the warning shows only after a change made outside the app.
- **K3.** The check tracks changes made outside the app (e.g. `kubectl config use-context` in a terminal) within a few seconds, and the warning clears once the two match.
- **K4.** No warning when the kubeconfig has no `current-context` or can't be read.

## Design
- `kh-kube::kubectl_context()` re-reads the kubeconfig (same files as R1) and returns `current-context`. Names only.
- The app polls it every 3s on the background executor, never the UI thread, and re-renders only when it changes.
