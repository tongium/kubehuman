# Spec: menu bar icon

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md); its rules still apply.

## Requirements
- **MB1.** While the app runs, a small monochrome icon sits in the macOS menu bar (a template image, so it follows light and dark). Tooltip: `KubeHuman`.
- **MB2.** Clicking it opens a menu:
  | Item | Does |
  |---|---|
  | `Contexts` (disabled heading) | — |
  | One item per context, full name, ✓ on the app's context | Picks it (MB3) |
  | `No contexts` (disabled), when there are none | — |
  | Separator | — |
  | `Open KubeHuman` | Brings the window forward, opening one if none is open |
  | `Quit KubeHuman` (⌘Q shown) | Quits the app |
- **MB3.** Picking a context:
  - Window open: same as picking it in the picker ([M10](../manage/spec.md)). The window isn't brought forward.
  - No window (Keep in Dock): makes it `kubectl`'s current context, so the next window starts on it (R1). A failure is logged by name only.
- **MB4.** The menu follows the app: the context list and ✓ update after a switch or a delete ([M11](../manage/spec.md)).
- **MB5.** Other platforms: no icon.

## Design
- `kubehuman::tray` (macOS only) owns an `NSStatusItem` built with `objc2-app-kit`. Icon: SF Symbol `helm`; falls back to the title `KH` if the symbol is missing.
- The view pushes context names and the current one to `tray::sync`, which rebuilds the menu only when they change.
- Menu clicks go to an Objective-C target object that sends an event down a channel; a GPUI foreground task handles it (pick, open, quit). Kubeconfig writes run on the background executor.
