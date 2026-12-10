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

1. A session-start hook records the exact conversation ID, terminal identity
   and working directory in a private local file.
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

**Alpha. Linux and macOS**, herdr-core, and fish, zsh or bash for the prompt
hook. Building requires Rust 1.100 or newer. Tests have run with hc 0.1.23 on
Linux (x86_64) and macOS (ARM64), and with hc 0.1.22 also on Linux (ARM64);
run the integration suite when using
a different hc version. See [macOS notes](docs/installation.md#macos).

| Harness | Resume behavior | Verification |
| --- | --- | --- |
| Codex CLI | Exact conversation, `--no-daemon` | The hook-only build passed a real Linux ARM64 reboot with Codex CLI 0.172.0; also real-hc fixture integration |
| Claude Code | Exact conversation, native/npm process recognition | Real hook subprocess + real hc + simulated Claude; real Claude reboot still unverified |

This project does not install agent CLIs, authenticate them, or carry over
arbitrary launch flags. Resumed agents load their own current settings.
One-shot `codex exec`, `claude -p` and non-persistent Claude sessions are excluded.
Terminals must have `keep` enabled.

Prebuilt Linux and macOS (x86_64 and ARM64) archives and checksums are
produced by the [release workflow](docs/releasing.md). Extract an archive, put
its `hc-resume` in a directory on `PATH`, and run `hc-resume install --dry-run`,
or build from source below.
macOS binaries are not notarized; see [releasing](docs/releasing.md) for the
quarantine attribute of browser downloads.

## Install from this checkout

Install the binary where `PATH` finds it, then review and apply the
installation. Hooks and the core shell reference that path, so upgrading the
binary in place needs no reinstallation; the checkout is not needed at runtime.

```sh
cargo install --path . --locked
hc-resume install --agents codex claude --dry-run
hc-resume install --agents codex claude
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

Select only the harnesses you use. There is no configuration file: a recovered
agent is run by name from the terminal's `PATH`, with the configuration
directory variables it was started with.

Review the newly installed hooks in your agent. Codex requires trusting the
specific hook through `/hooks`. The installer never changes hook trust.
Start a new session after enabling its hook.

hc starts its core on demand (over SSH via `hc connect`) and manages logout
lingering itself; hc-resume installs no service. To upgrade from 0.3.0 or
earlier, run its `hc-resume uninstall` first, then install this version.

The installer preserves unrelated JSON settings/hooks and backs up changed files.
It refuses to replace an existing custom core shell automatically; see
[custom shells](docs/installation.md).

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
# (run inside that terminal; another terminal's ID is refused)
hc-resume record t1 <exact-codex-session-uuid>
hc-resume record --agent claude t2 <exact-claude-session-uuid>

# Stop automatically resuming a specific terminal (of the core this runs in,
# or CORE/tN as `hc-resume status` prints it):
hc-resume forget t1
```

## Test and extend

```sh
make test         # no hc, credentials or agent installation needed
HC_BIN=/absolute/path/to/hc make integration  # private real hc cores; needs cc and node
```

`HC_BIN` is always required; the integration tests fail without it.
Tests never use production hook files, records, or conversation history. Integration
fixtures simulate the agents, but run real hooks, process checks and hc RPCs.

Harness-specific behavior lives in `src/harness.rs`: process detection,
transcript validation, hook filtering and resume arguments. The recovery engine
is shared. Recovery eligibility and settle rules are checked by data-driven
cases in `tests/spec/recovery.json`. Follow
[the contributor guide](CONTRIBUTING.md) and [adapter guide](docs/adding-harnesses.md).

GitHub Actions runs Rust tests, fmt, Clippy, the process regressions and the
real-hc integration suite against pinned, checksummed hc releases on Linux
x86_64 and macOS ARM64. Release archives are built only by the release
workflow. Details are in [testing](docs/testing.md).

## Important limits

- Restores saved conversations, not memory, unfinished shell commands, or an
  agent's last prompt. History is limited to what the agent durably saved.
- Only an exit with status 0 closes a record: seen at a prompt with the init
  line, or by the recovery wrapper for an agent it resumed. A conversation that
  crashed, was killed, or was started from a shell without the init line stays
  recorded and is resumed after a later recovery; use `hc-resume forget` to
  stop that.
- An agent started as the terminal program has no prompt. hc does not recreate
  a terminal whose program exited with a code, so its record is simply unused.
- A recovery that fails, or is interrupted within its first 30 seconds, remains
  `attempting` instead of looping. Manually resume and record it again if needed.
- A hook is accepted only while hc reports its terminal as live and kept with
  that agent (or the recovery wrapper resuming it) in the foreground. A Claude
  started while the owner stays in the foreground, such as `claude -p` from the
  owner's tools, cannot replace the owner's record; other agents started inside
  an agent are not tracked. This guard is best effort: a nested
  `claude --resume <id> -p` reports a resume, like a switch inside the owner,
  and replaces the record. Inspect `hc-resume status`.
- Codex run through its shared daemon executes hooks with the environment of
  the terminal that started the daemon, so its sessions can be recorded for the
  wrong terminal. The init line's `codex` function adds `--no-daemon`; keep it
  if you define your own `codex`.
- While the root shell has any stopped job, even one unrelated to the agent,
  its prompts settle nothing, so an agent exiting then stays recorded.
- Only the root shell started by the recovery wrapper settles records, so
  terminals created before installation never close theirs automatically.
- A new session must be recorded before a crash. No reliable session ID can be
  reconstructed from hc alone if the hook never ran.
- Do not combine it with another resume mechanism for the same agent, such as
  an adapter that makes Claude report an OSC 7577 resume command to hc (e.g.
  subils/Comeback): hc would resume the conversation itself, and hc-resume
  would resume it a second time.
- Transcript formats are upstream implementation details and can change.
- The hc-resume executable must remain present while core uses it as its
  shell. Run `hc-resume uninstall` before removing it from `PATH`.

## Uninstall

```sh
hc-resume uninstall --dry-run
hc-resume uninstall
```

Remove the `hc-resume init` line from your shell configuration first.
Uninstall removes only managed hooks and the managed core shell setting, then
remove the binary with whatever installed it. Keeps recovery records and backups.
It does not kill existing core terminals. See [installation details](docs/installation.md).

## License

MIT. See [LICENSE](LICENSE). Dependencies retain their own licenses.
