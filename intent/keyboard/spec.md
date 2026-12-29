# Spec: keyboard and menus

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md); its rules still apply.

## Requirements

### Panes
- **K1.** The window has three panes: sidebar, list and detail. Exactly one has keyboard focus, marked by an accent line on its top edge. The search field (R9) counts as the list when the Search page shows.
- **K2.** Tab moves focus to the next pane, Shift-Tab to the previous one. Neither does anything while a popover is open.

### Keys per pane
| Pane | ↑ ↓ | ← → | Enter | Esc |
|---|---|---|---|---|
| Sidebar | Previous or next page or pinned type ([B5a](../browse/spec.md)), shown at once | — | Focus the list | — |
| List (its filter field keeps focus, so typing filters) | Open the previous or next row, scrolled into view | Move the text cursor | Expand or collapse a parent row (B3); pick a type (Built-in, Custom resources) | Clear the filter; if empty, close the detail |
| Detail | Scroll | Previous or next tab | — | Focus the list |
| Search field | Open the previous or next result | Move the text cursor | Focus the detail | Clear and go back (unchanged) |

- **K3.** Rows follow the order shown on screen, including sorts (U3, U6) and expanded children (B3).

### Menus
- **K4.** The menu bar has:
  - **kubehuman:** About, Settings…, Services, Quit (unchanged).
  - **Go:** every sidebar page (⌘1–⌘9, then ⌘0, in sidebar order, skipping Jobs ⇧⌘J, Built-in ⇧⌘B and Helm ⇧⌘H), Search (⌘F), Switch Context (⌘K), Choose Namespaces (⇧⌘N), Refresh (⌘R), Cluster Info (⌘I, [cluster-info C1](../cluster-info/spec.md)), Back (⌘[) and Forward (⌘]) through detail links ([R19](../spec.md)).
  - **Help:** Keyboard Shortcuts (⌘/). macOS adds its menu search here, which finds and highlights any menu item.
- **K5.** Keyboard Shortcuts opens a sheet listing every shortcut, grouped as in the menus plus the pane keys above. Esc or a click outside closes it.
- **K6.** While an editor has focus, its keys win over the pane keys (↑ ↓ ← → Enter Tab Esc ⌘C): see [manage Design → Editor](../manage/spec.md). A terminal takes every key but ⌘ shortcuts: see [exec X6](../exec/spec.md).

## Design
- **Shortcuts:** one table in `kubehuman::keys` feeds the key bindings, the Go menu and the sheet. The README doesn't list shortcuts; ⌘/ shows them in the app.
- **Focus:** the list pane is the list's filter field (or the search field); sidebar and detail are the root view with a `Pane` value. Arrows in fields reach the app through the field's existing Up, Down, Confirm and Cancel events, so text editing keys are untouched.
- **Search field position:** the top bar puts it on the right, before Settings and Refresh. It's 480px wide and shrinks with the window.

## Out of scope
- Rebinding shortcuts.
- Keyboard control inside popovers beyond what they already do (filter, ↑ ↓, Enter, Esc).
