# Settings dialog

A ⚙ button in the top bar opens a dialog to edit everything in `config.toml`, plus the theme.
Today the file can only be edited by hand, followed by a restart.

## What the user sees

- **Top bar**: ⚙ ("Settings" on hover) replaces the ☀/🌙 theme toggle.
- **Dialog**: a modal with two tabs, General and Tools. Footer: Open config file, Cancel, Save.
- **General**
  - Theme: System / Light / Dark. Previewed right away; Cancel puts the saved one back.
  - Default tool: one of the tools in the Tools tab.
  - Analysis timeout (seconds), max diff size (characters), PRs per search (1–1000).
  - Terminal command: one argument per line; empty means the system default.
- **Tools**: one row per tool (name, command, "not installed" when the command is missing), with
  Edit and ✕ (remove), and "+ Add tool". Edit opens a form in place of the list, with Back:
  - Name, command, args, "send the prompt on stdin", model args, models, default model.
  - Ask tab: Built-in default / Off / Custom args (the three states of `chat_args`).
  - Lists are edited one item per line, so args holding spaces need no quoting.
- Nothing but the theme preview takes effect before Save. Cancel, ✕ and Esc discard edits.

## Behaviour

- **Theme** is a new `theme` key in `config.toml`: `system` (default, as today), `light` or `dark`.
  It is applied at startup, so the choice now survives a restart.
- **Opening** re-reads `config.toml`, so edits made by hand since startup show up. If it can't be
  parsed, the dialog shows the error and Save is disabled: the file is never overwritten.
- **Save** is disabled, with the reason shown, unless there is at least one tool and every tool has
  a name (unique) and a command.
- **Save** writes the file, then applies it: new config in use, config error banner cleared, tool
  picker rebuilt. If the file changed on disk since the dialog opened, or can't be written, the
  error is shown, the dialog stays open and nothing is applied.
- **Picker**: the picked tool and models are kept by tool name. If the default tool was changed, the
  new default is picked; if the picked tool is gone, the startup rule applies.
- Renaming or removing the default tool updates the default (removed: first tool).
- Running analyses, Ask sessions and map jobs hold their own copy of the tool and are not affected.
  A new search limit applies from the next refresh.
- **Version**: saved files carry `version = 1`. Without it, the existing migration would restore
  the defaults of a tool whose model args were cleared in the dialog.
- **Limitation**: saving rewrites the file, so hand-written comments and unknown keys are dropped.

## Code

| File | Change |
|---|---|
| `src/features/settings/state.rs` | `Settings`: the draft, open/validate/save, no UI. Takes the config path, so tests use a temp file |
| `src/features/settings/view.rs` | The modal and its tabs; returns `Saved(Config)` or `Closed` |
| `src/features/settings/tool_form.rs` | Form for one tool |
| `src/core/config.rs` | `theme` field, `save` |
| `src/features/providers/picker.rs` | `set_providers`, keeping the picks by name |
| `src/app/mod.rs`, `top_bar.rs` | Hold and show the dialog, apply saved config, ⚙ button, startup theme |
| `src/app/snapshots.rs` | New files in the glyph check; a snapshot of each tab |
| `README.md` | Settings section, layout, updated config example |

No new dependencies. Open config file runs `open -t` on macOS and `xdg-open` on Linux.

## Tests

- A config without `theme` loads as `system`; save then load gives the same config.
- Validation: no tools, empty name, duplicate name, empty command.
- An invalid file, or one changed since opening, is left untouched.
- Renaming and removing the default tool.
- The three `chat_args` states survive the form; a multi-word arg stays one arg.
- Picker keeps its picks, follows a changed default, and survives the picked tool's removal.
- Snapshots of both tabs and the form, in light and dark, checked by eye.
