# Spec: shell into a container

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md), [../browse/spec.md](../browse/spec.md) and [../manage/spec.md](../manage/spec.md); their rules still apply. Changes B6b "never run" for exec rows.

## Requirements

### Start
- **X1.** Each EXEC row in the Commands tab ([B6b](../browse/spec.md)) has an **Open shell** (play icon) button beside Copy.
- **X2.** It opens the confirm dialog ([M1](../manage/spec.md)): "Open a shell in this container?", naming the context, `namespace/pod` and container. **Open shell** there starts it. It's sent to the context the dialog was opened in (M3).
- **X3.** The shell is `bash` if the container has it, else `sh`. A container without `sh` (distroless) fails with "This container has no shell". A 403 reads "No access to exec".

### Terminal
- **X4.** The shell opens in a terminal sheet over the list and detail panes; the sidebar, Sessions panel and top bar stay usable. Its header names the container, `namespace/pod` and the context, with **Hide** (minimize icon) and **End** (×) icon buttons.
- **X5.** It's a full terminal: colours (16, 256 and true colour), bold, dim, underline, inverse, cursor, full-screen programs (vim, less, top), 10,000 lines of scrollback (wheel; on the alternate screen the wheel sends arrow keys). It fits the sheet and follows its size.
- **X6.** **Keys:** while the terminal has focus every key goes to the shell, including Tab, Esc, arrows and Ctrl-letter. ⌘ shortcuts stay with the app, except ⌘V (paste, bracketed when the program asks) and ⌘C (copies the text selected by dragging; with no selection, nothing).
- **X7.** When the shell exits, the terminal says so with the exit code (or why the connection closed) and keeps its text until ended.

### Shells in the Sessions panel
- **X8.** Each shell is a row in the **SHELLS** section of the Sessions panel ([spec Design → UI](../spec.md)), above PORT FORWARDS ([P7](../port-forward/spec.md)). Each row: a status dot (green running, faint after exit), the container, a faint `pod` line (context first when not the active one), and **End** (×). Clicking the row shows its sheet. Pane keys don't reach these rows.
- **X9.** **Hide**, or picking a sidebar page, hides the sheet and keeps the shell running; its row stays in the Sessions panel.

### Lifetime and safety
- **X10.** A shell keeps running across context and page switches. End, quitting, closing the window, Clear cache or Reset settings ends it.
- **X11.** Output stays in memory only and is dropped when the shell is ended. It's never logged, written to disk or `Debug`-printed; `alacritty_terminal` and `vte` logging is off at every `RUST_LOG` level, since it can echo shell output.
- **X12.** The terminal ignores clipboard requests from the container (OSC 52 off), so a pod can't read or set the clipboard.

## Design
- **Backend** (`kh-kube::exec`): `Backend::exec(configs, ExecRequest) -> ExecHandle`.
  - Streaming client (no read timeout), like logs. `AttachParams::interactive_tty()` with the container, command `sh -c 'command -v bash >/dev/null && exec bash || exec sh'`.
  - The first `TerminalSize` is sent before any output is read.
  - `ExecHandle { output: Receiver<ExecEvent>, input: Sender<ExecInput> }`. `ExecInput::Bytes` and `Resize` are written on the tokio runtime. `ExecEvent::Output(bytes)`, `Exited(String)`. Dropping the handle aborts the task and the stream.
- **Keys** (`kh-core::term_keys`): a key name, modifiers, typed text and the app-cursor mode to bytes. Unit-tested.
- **Terminal** (`kubehuman::terminal`): an entity with `alacritty_terminal::Term` (state only; its local PTY and event loop aren't used) and a `vte` processor.
  - Events: `PtyWrite` replies go back to the shell; colour and size requests are answered from the theme and cell size. Clipboard events are dropped.
  - Draws one shaped line per row, with runs split where style changes, background runs and the cursor. Menlo; cell size from the text system. ANSI palette per light/dark theme.
  - Key context `Terminal`: Tab, Shift-Tab, Esc, arrows and Enter are bound to `NoAction` there, so the app's pane keys ([keyboard](../keyboard/spec.md)) don't take them.
- **Sessions** (`kubehuman::shell`): `KubeHuman.shells: Vec<Shell>` and the shown one. Dropped with the view (X10).
- **Confirm:** `manage::Action::OpenShell { namespace, pod, container }`; like M11 it's done when confirmed, without a save in flight.

## Out of scope
- Mouse reporting to programs; double- and triple-click selection.
- IME composition (typed characters arrive as the key's text).
- Choosing the command, several shells shown side by side, tabs.
- `kubectl attach` and debug containers.
