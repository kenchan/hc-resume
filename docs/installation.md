# Installation and migration

Run the installer as your regular user. `--dry-run` only reports paths; it does
not create backups or directories. `--enable` additionally reloads systemd and
enables/starts the two user units. The installer never reboots the host.

Paths follow `XDG_CONFIG_HOME`, `XDG_STATE_HOME` and `XDG_RUNTIME_DIR`; defaults
are the usual user directories. Agent configuration directories follow
`CODEX_HOME` and `CLAUDE_CONFIG_DIR` when initially configured. Existing
hc-resume configuration values are preserved on reinstall.

The generated launcher pins hc-resume config/state locations. It references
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
- `hc-resume.service` and `hc-resume-core.service` under `systemd/user`
- An install manifest and private backups under the hc-resume state directory

Build with `cargo build --release --locked`, then use
`./target/release/hc-resume install --dry-run` and
`./target/release/hc-resume install --enable`. Runtime needs no Python.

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

## Linger and service lifecycle

`loginctl enable-linger USER` lets systemd user services start without an SSH
login. This is separate from session recovery. The installer does not change it.

The core unit is a oneshot bootstrap with `RemainAfterExit` and
`KillMode=process`. Disabling that unit does not terminate existing core
terminals. The monitor only reads hc and manages records; restarting the monitor
does not restart agents.

The core and monitor have a narrow, explicit PATH containing installed binary
directories. Environment variables used only in an interactive shell are not
automatically available at boot. Agents must be able to load their normal
authentication/configuration without relying on an unpersisted shell variable.

## Uninstall

`hc-resume uninstall --dry-run` reports managed changes. Without dry-run, the installer
first disables/stops its units, removes only the marked shell block and its own
hook commands, then removes the launcher, binary, units and manifest. Records and
backups remain. Unrelated settings and linger are preserved.

If the managed shell block was edited, uninstall fails before deleting the
launcher. Remove the core reference manually rather than leaving core pointing
at a missing executable.

## Interrupted operations

Installation stages all writes and backups before changing existing files. It
publishes the executable and launcher before references to them, retains a
manifest for cleanup, and rolls back committed files on ordinary write errors.
If rollback itself fails, the error identifies private backups with a
`restore.json` mapping. Cross-file updates cannot be atomic across power loss.

Uninstall retains its manifest until unit removal and daemon-reload succeed.
Rerun the same uninstall command after resolving a failure; already-removed
managed settings and files are accepted. An edited custom shell still requires
manual review. Reinstallation preserves a manifest-tracked trusted compatibility
hook instead of adding a second direct hook.
