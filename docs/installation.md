# Installation

Run the installer as your regular user. `--dry-run` only reports paths; it does
not create backups or directories. No service is installed. The installer never
reboots the host. To upgrade from 0.1.0, run its `hc-resume uninstall` first,
then install this version.

Paths follow `XDG_CONFIG_HOME` and `XDG_STATE_HOME`; defaults
are the usual user directories. Hooks go into the agent configuration
directories that `CODEX_HOME` and `CLAUDE_CONFIG_DIR` select in the installing
shell (`~/.codex` and `~/.claude` when unset). hc-resume itself does not store
these directories: each record keeps the variables the agent was started with,
and recovery sets exactly those, so a resumed agent uses the same configuration
and login as the original. Existing hc-resume configuration values are
preserved on reinstall.

The generated launcher pins hc-resume config/state locations and exports its own
path as `HC_RESUME_LAUNCHER`, which `hc-resume init` embeds in the prompt hook. It references
the native binary copied to `~/.local/lib/hc-resume/hc-resume`. The source
checkout can be moved after installation. Agent executable
locations are configurable in `hc-resume/config.json` and initially discovered
from PATH (or supplied with installer flags).

The installer creates:

- `~/.local/bin/hc-resume` (launcher with pinned config/state)
- `~/.local/lib/hc-resume/hc-resume` (Rust binary)
- `hc-resume/config.json` under the config directory
- A marked `shell` block in `herdr-core/config.toml`
- Selected agent SessionStart hooks, preserving unrelated keys and handlers
- An install manifest and private backups under the hc-resume state directory

Build with `cargo build --release --locked`, then use
`./target/release/hc-resume install --dry-run` and
`./target/release/hc-resume install`.

## Prompt hook

Add one line to the configuration of the shell you use inside hc:

```sh
hc-resume init fish | source          # ~/.config/fish/config.fish
eval "$(hc-resume init zsh)"          # ~/.zshrc
eval "$(hc-resume init bash)"         # ~/.bashrc
```

The installer never edits shell configuration. Outside hc (no `HC_TERMINAL_ID`)
the snippet does nothing. Inside hc it registers a hook (`fish_postexec`, zsh
`precmd`, bash `PROMPT_COMMAND`) that passes the previous command's exit status
to `hc-resume settle`. A record is closed only when its agent has exited, the
status is 0, and the shell is the terminal's root shell that the recovery
wrapper started for the terminal's current incarnation. While the shell has a
stopped job (Ctrl+Z), its prompts settle nothing. The first non-zero status after an agent exits is
remembered, so later successful commands do not close that record.

An agent resumed by the recovery wrapper is supervised by it, and the wrapper
itself closes the record when that agent exits with status 0. Only agents you
start from the shell need the line: without it their records are never closed
automatically, and recovery then resumes conversations you ended yourself.

Unless a `codex` function or alias already exists, the snippet also defines
`codex` to add `--no-daemon` (not when `--no-daemon` or `--remote` is given).
Pass `--no-codex` to `init` to omit it. Codex run through its shared daemon
executes hooks with the environment of whichever terminal started the daemon,
so they can be attributed to the wrong terminal; keep `--no-daemon`.

## Custom shells

An existing unmanaged core `shell` setting causes planning to fail before any
write. Save the old shell argv, remove that setting yourself, and run the
installer. Then set hc-resume's `shell` array to your saved argv. This is the
normal shell that takes over after recovery; it must not point back to the
recovery wrapper. Do not remove a script while core still references it.

## Child terminals

Children started with `hc run --bg` are recovered only when they are kept
(`hc run --bg --keep`). Measured with hc 0.1.22: after `hc server stop` and
`start`, a kept child is recreated as a shell in place (same address and
`created_ms`, `parent` and `die_with_parent: true` retained), so its recorded
agent is resumed like any kept terminal. A child without `--keep` ends with
`state: finished, reason: server_stop` and is not recovered.

## macOS

The installer and runtime are the same as on Linux; nothing is installed as a
LaunchAgent. hc-resume uses the XDG-style paths above (`~/.config`,
`~/.local/state`), not `~/Library`, and finds the core through the
`HC_TERMINAL_SOCKET` hc sets in every terminal, so the core's macOS socket
location needs no configuration.

- Install hc from the official macOS archive (or keep it current with
  `hc update`) so that `hc` and the core use the same build. The core reads
  `~/.config/herdr-core/config.toml`, where the installer adds its `shell`
  block.
- Agent paths are discovered from `PATH` at installation and must be absolute;
  Homebrew (`/opt/homebrew/bin`), npm global or mise installations work. Pass
  `--codex`/`--claude` when the installer's `PATH` differs from your shell's.
  The recovered agent runs with the core's environment, which may not include
  your login shell's `PATH` additions.
- The launcher is installed in `~/.local/bin`, which is not on macOS's default
  `PATH`. Add it before the init line (for example `path=(~/.local/bin $path)`
  in `~/.zshrc`), or call the launcher by its full path:
  `eval "$(~/.local/bin/hc-resume init zsh)"`.
- The default login shell is zsh: add the init line to `~/.zshrc`. The system
  `/bin/bash` 3.2, bash 5 and fish work too.
- After a reboot, recovery begins when the core starts again, for example when
  the Herdr app connects or the first `hc` command runs.

## Core lifecycle

hc starts its core on demand, for example over SSH through `hc connect`, and
manages logout lingering itself. Recovery runs inside the core's recreated
terminals, so it begins whenever the core starts again. hc-resume installs no
service and nothing of it runs in the background.

Recovered agents run with the core's environment. Agents must be able to load
their normal authentication/configuration without relying on a variable set
only in an interactive shell.

## Uninstall

Remove the `hc-resume init` line from your shell configuration first.
`hc-resume uninstall --dry-run` reports managed changes. Without dry-run, the
installer removes only the marked shell block and its own hook commands, then
removes the launcher, binary and manifest. Records and backups remain. Unrelated settings are preserved.

If the managed shell block was edited, uninstall fails before deleting the
launcher. Remove the core reference manually rather than leaving core pointing
at a missing executable.

## Interrupted operations

Installation stages all writes and backups before changing existing files. It
publishes the executable and launcher before references to them, retains a
manifest for cleanup, and rolls back committed files on ordinary write errors.
If rollback itself fails, the error identifies private backups with a
`restore.json` mapping. Cross-file updates cannot be atomic across power loss.

Uninstall retains its manifest until file removal succeeds.
Rerun the same uninstall command after resolving a failure; already-removed
managed settings and files are accepted. An edited custom shell still requires
manual review. Reinstallation replaces the manifest-tracked hook command instead
of adding a second one.
