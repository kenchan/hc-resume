# hc-resume

Resume coding-agent conversations in the same **herdr-core** terminal after a
machine reboot or lost terminal process. Currently includes **Codex CLI** and
**Claude Code**, with an adapter interface for additional harnesses.

This is an independent community project for `hc`, not the older Herdr TUI.
Herdr Mobile and the desktop app use the restored terminal normally; no client
plugin is required. This does not restore process memory or replay a task prompt.

[日本語](README.ja.md) · [Installation](docs/installation.md) ·
[Add a harness](docs/adding-harnesses.md) · [Testing](docs/testing.md)

## How it works

1. A session-start hook records the exact conversation ID, terminal identity,
   working directory and process identity in a private local file.
2. A prompt hook in your shell (`hc-resume init`) closes the record when the
   agent exits with status 0, which is the evidence of a deliberate exit
   (for example `/exit` or Ctrl+C). Any other ending, such as a signal, a crash, a
   shutdown or a lost terminal, keeps the record.
3. When core recreates a kept terminal, a recovery shell claims its record and
   runs `codex --no-daemon resume <id>` or `claude --resume <id>`.
4. When that program ends, the normal shell takes over.

Nothing runs in the background: there is no monitor and no service. Recovery
starts whenever the core starts again, for example when Herdr reconnects.

Records are bound to the core ID and terminal creation time, not just `t1`.
Recovery attempts are claimed before execution to prevent repeated starts.
Files are written with atomic replacement and file/directory `fsync`.

## Status and requirements

**Alpha. Linux only**, herdr-core, and fish, zsh or bash for the prompt hook.
The runtime is a native Rust binary; Python is only used for reference/integration tests.
Building requires Rust 1.100 or newer. Tests have run with hc 0.1.18;
run the integration suite when using a different hc version.

| Harness | Resume behavior | Verification |
| --- | --- | --- |
| Codex CLI | Exact conversation, `--no-daemon` | Python prototype and the Rust prototype passed a real host reboot; Rust also passes real-hc fixture integration |
| Claude Code | Exact conversation, native/npm process recognition | Real hook subprocess + real hc + simulated Claude; real Claude reboot still unverified |

This project does not install agent CLIs, authenticate them, or carry over
arbitrary launch flags. Resumed agents load their own current settings.
One-shot `codex exec`, `claude -p` and non-persistent Claude sessions are excluded.
Terminals must have `keep` enabled.

Prebuilt Linux x86_64/ARM64 archives and checksums are produced by the
[release workflow](docs/releasing.md). Extract an archive and run its `hc-resume
install --dry-run` command, or build from source below.

## Install from this checkout

Build the binary, then review and apply the installation. The installer copies
the binary into `~/.local/lib/hc-resume/`; the checkout is not needed at runtime.

```sh
cargo build --release --locked
./target/release/hc-resume install --agents codex claude --dry-run
./target/release/hc-resume install --agents codex claude
```

Then add one line to your shell configuration. It does nothing outside hc
terminals:

```sh
hc-resume init fish | source          # ~/.config/fish/config.fish
eval "$(hc-resume init zsh)"          # ~/.zshrc
eval "$(hc-resume init bash)"         # ~/.bashrc
```

Inside hc, Codex must run without its shared daemon, otherwise its hooks run
outside the terminal and cannot be recorded. Unless you already define a
`codex` function or alias, the init line defines one that adds `--no-daemon`
(skip it with `--no-codex`). Scripts and hc templates must pass `--no-daemon`
themselves.

The installer discovers binaries through `PATH`; override with `--codex`
or `--claude` followed by an absolute executable path. Select only the harnesses
you use. Missing agent binaries may be installed later, but cannot be resumed yet.

Review the newly installed hooks in your agent. Codex requires trusting the
specific hook through `/hooks`. The installer never changes hook trust.
Start a new session after enabling its hook.

hc starts its core on demand (over SSH via `hc connect`) and manages logout
lingering itself; hc-resume installs no service. Reinstalling over a previous
version stops, disables and removes its old systemd units.

The installer preserves unrelated JSON settings/hooks and backs up changed files.
It refuses to replace an existing custom core shell automatically; see
[custom shells and migrating from a local prototype](docs/installation.md).

## Use

```sh
hc run --keep            # then start `codex` or `claude` in its shell
# Or start the agent as the terminal program:
hc run --keep -- codex --no-daemon
hc run --keep claude

hc-resume status
hc-resume harnesses
```

An `active` record shows the harness, exact session ID and folder. A machine
reboot should bring that recorded conversation back in its existing terminal.
Closing the whole terminal remains final.

```sh
# Explicitly associate an already running interactive session:
hc-resume record t1 <exact-codex-session-uuid>
hc-resume record --agent claude t2 <exact-claude-session-uuid>

# Stop automatically resuming a specific terminal:
hc-resume forget t1
```

## Test and extend

```sh
make test         # no hc, credentials or agent installation needed
make integration  # private real hc cores; requires hc, cc and node
```

Use `HC_BIN=/path/to/hc make integration` if hc is not on `PATH`.
Tests never use production hook files, records, or conversation history. Integration
fixtures simulate the agents, but run real hooks, process checks and hc RPCs.

Harness-specific behavior lives in `src/harness.rs`: process detection,
transcript validation, hook filtering and resume arguments. The recovery engine
is shared. The frozen Python prototype and its tests live under
`tests/reference/`; both implementations check the same recovery cases in
`tests/spec/recovery.json`. Follow
[the contributor guide](CONTRIBUTING.md) and [adapter guide](docs/adding-harnesses.md).

GitHub Actions runs Rust tests, fmt, Clippy, the Python reference tests, and a
release build on Linux. Integration
can be dispatched with a trusted hc binary URL and its SHA-256. No hosted CI run
has happened until this repository is pushed; local results are documented in
[testing](docs/testing.md).

## Important limits

- Restores saved conversations, not memory, unfinished shell commands, or an
  agent's last prompt. History is limited to what the agent durably saved.
- Only an exit with status 0 seen at a prompt with the init line closes a
  record. A conversation that crashed, was killed, or ran in a shell without the
  init line stays recorded and is resumed after a later recovery; use
  `hc-resume forget` to stop that.
- An agent started as the terminal program has no prompt. hc does not recreate
  a terminal whose program exited with a code, so its record is simply unused.
- A recovery that fails, or is interrupted within its first 30 seconds, remains
  `attempting` instead of looping. Manually resume and record it again if needed.
- Hooks must run in the right terminal's process tree. Ambiguous daemon or
  nested-worker associations are rejected; inspect `hc-resume status`.
- A new session must be recorded before a crash. No reliable session ID can be
  reconstructed from hc alone if the hook never ran.
- Transcript formats are upstream implementation details and can change.
- The installed recovery binary and launcher must remain present while core
  uses them as its shell. Uninstall before deleting the installed files.

## Uninstall

```sh
hc-resume uninstall --dry-run
hc-resume uninstall
```

Remove the `hc-resume init` line from your shell configuration first.
Uninstall removes only managed hooks, the managed core shell setting, launcher,
binary and any units left by older versions. Keeps recovery records and backups.
It does not kill existing core terminals. See [installation details](docs/installation.md).

## License

MIT. See [LICENSE](LICENSE). Binary archives also include third-party crate
license texts and Rust standard-library notices; those components retain their
own licenses.
