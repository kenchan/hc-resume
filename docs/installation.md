# Installation and migration

Run the installer as your regular user. `--dry-run` only reports paths; it does
not create backups or directories. No service is installed; `--enable` is still
accepted and ignored. The installer never reboots the host.

Paths follow `XDG_CONFIG_HOME`, `XDG_STATE_HOME` and `XDG_RUNTIME_DIR`; defaults
are the usual user directories. Agent configuration directories follow
`CODEX_HOME` and `CLAUDE_CONFIG_DIR` when initially configured. Existing
hc-resume configuration values are preserved on reinstall.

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
`./target/release/hc-resume install`. Runtime needs no Python.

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
status is 0, and the shell is the terminal's root shell in the same boot. The
first non-zero status after an agent exits is remembered, so later successful
commands do not close that record. Without the line, records are never closed
automatically; recovery then resumes conversations you ended yourself.

Unless a `codex` function or alias already exists, the snippet also defines
`codex` to add `--no-daemon` (not when `--no-daemon` or `--remote` is given).
Pass `--no-codex` to `init` to omit it. Codex run through its shared daemon
executes hooks outside the terminal; those registrations are rejected.

## Custom shells

An existing unmanaged core `shell` setting causes planning to fail before any
write. Save the old shell argv, remove that setting yourself, and run the
installer. Then set hc-resume's `shell` array to your saved argv. This is the
normal shell that takes over after recovery; it must not point back to the
recovery wrapper. Do not remove a script while core still references it.

## Migrating from the local prototype

The earlier prototype used absolute paths in a plain core shell setting and
hook commands pointing directly at `hc_resume.py`. Stop its monitor, save its
configuration, remove only those old hook entries and its core shell setting,
then install the new version. Do not stop live agent terminals just to migrate.

Existing recovery records are compatible: a missing `program` field means Codex.
The new installer does not automatically adopt or remove old unmanaged hooks.
Review hook trust after migration because the hook command changes.

## Core lifecycle and upgrades

hc starts its core on demand, for example over SSH through `hc connect`, and
manages logout lingering itself. Recovery runs inside the core's recreated
terminals, so it begins whenever the core starts again. hc-resume installs no
service and nothing of it runs in the background.

Versions before the prompt hook installed `hc-resume.service` (a monitor) and
`hc-resume-core.service`. Installing this version reads the previous manifest,
then stops, disables and removes those units and reloads systemd before any
other change, so an old monitor no longer closes records by its old rules. A
monitor still started from an old unit exits immediately. Disabling the old
core unit does not terminate existing core terminals.

Recovered agents run with the core's environment. Agents must be able to load
their normal authentication/configuration without relying on a variable set
only in an interactive shell.

## Uninstall

Remove the `hc-resume init` line from your shell configuration first.
`hc-resume uninstall --dry-run` reports managed changes. Without dry-run, the
installer disables/stops units left by older versions, removes only the marked
shell block and its own hook commands, then removes the launcher, binary, units
and manifest. Records and backups remain. Unrelated settings are preserved.

If the managed shell block was edited, uninstall fails before deleting the
launcher. Remove the core reference manually rather than leaving core pointing
at a missing executable.

## Interrupted operations

Installation stages all writes and backups before changing existing files. It
publishes the executable and launcher before references to them, retains a
manifest for cleanup, and rolls back committed files on ordinary write errors.
If rollback itself fails, the error identifies private backups with a
`restore.json` mapping. Cross-file updates cannot be atomic across power loss.

Uninstall retains its manifest until file removal (and, for older installs,
unit removal and daemon-reload) succeeds.
Rerun the same uninstall command after resolving a failure; already-removed
managed settings and files are accepted. An edited custom shell still requires
manual review. Reinstallation preserves a manifest-tracked trusted compatibility
hook instead of adding a second direct hook.
