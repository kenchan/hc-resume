# Testing

## Rust tests and regressions

`make check` runs `cargo test --locked`, rustfmt and Clippy with warnings
denied, using the toolchain pinned in `rust-toolchain.toml`. Linux or macOS,
Unix sockets and local process signals are required. The regressions also
compile a small fixture with `cc` and drive fish, zsh and bash through a
pseudo-terminal when they are installed (missing shells are skipped;
`--nocapture` prints which ran). No hc, credentials or agent installation is
needed. After dependency download, tests run without
network.

`tests/spec/recovery.json` holds 9 `eligibility` cases (may a recreated
terminal resume its record) and 6 `settle` cases (does a prompt of the root
shell close a record). Production Rust tests cover transcripts, interactive argv, records without a harness,
private atomic storage, installer preservation/idempotence/uninstall, shutdown signals, failed launch claims, failed resumed agents,
settling through the real binary (only the shell whose PID is in the root
token settles, not a child shell with the same token), `record` refusing
another terminal, stopped jobs, and shell fallback. CLI tests use a private
fake Unix-socket core.

`tests/regression.rs` uses a private fake core for nested harness ownership
(a cross-harness child, and `claude -p` started by the owning Claude), a
resumed agent switching conversations after a previous signal exit,
bookkeeping errors while an agent is live, and registering the same
conversation after a failed recovery attempt (the record becomes active
again). `tests/prompt_hook.rs` drives real shells with the `init` snippet
through `openpty`: only status 0 closes a record, a command run while the
agent is stopped (Ctrl+Z) does not close it but its deliberate exit after `fg`
does, a later success does not
close a record kept after a signal, other prompt hooks running first cannot
turn a signal into success, and a user-defined `codex` is never replaced. Two
Rust installer regressions cover failed installation, interrupted uninstall,
and replacing stale or duplicate managed hooks.

Before 0.2.0, a frozen Python prototype under `tests/reference/` served as a
migration oracle; it was removed once the runtime diverged from it (see the git
history for its last version).

## Real hc integration

`HC_BIN=/path/to/hc make integration` runs the ignored tests in
`tests/integration.rs` one at a time; they fail when `HC_BIN` is unset. Tests
create separate config/state/runtime directories and sockets; they never read
production hooks, records or conversations. They test the binary Cargo builds,
or the one at `HC_RESUME_BIN` (an absolute path, for example a release build).
They also need `node` on PATH and `cc`; simulated agents are shell scripts and
node programs.

- `*_recovers_exact_session_once`: exact Codex/Claude resume argv after core
  stop/start, stable terminal identity, Ctrl+C handling, normal exit, no repeat.
- `claude_hooks_record_and_recover_exact_sessions`: actual hook subprocess/stdin
  JSON, native/npm launchers, simultaneous sessions, pending transcripts,
  nested/print/non-kept exclusions, session switching and recovery-wrapper hooks.
- `real_prompt_hook_settles_only_deliberate_exits`: kept terminals that run the recovery wrapper
  and bash with the `init` snippet; a status 0 exit closes its record, a signaled
  agent keeps its record after a later successful command, and only that
  conversation is resumed after a core restart. Requires `/bin/bash`.

Local validation used Linux ARM64 and hc 0.1.18. Agents are simulated fixtures.
Rust tests and both real-hc integration drivers passed during migration. The
prompt-hook change was validated with all three drivers against the official
hc 0.1.22 Linux ARM64 release inside a Debian container (`rust:1.100-bookworm`
with zsh, fish and nodejs added). The Rust ports of the regressions and drivers passed in the same
container against hc 0.1.22. On macOS 26 (ARM64), `make check` (bash 5.3,
zsh, fish 4.9) and `make integration` passed natively against hc 0.1.22, both
an installed copy and the official macOS ARM64 archive; the prompt-hook driver
there uses the system `/bin/bash` 3.2. The prompt-hook regressions also pass
with `/bin/bash` 3.2 first on `PATH`, which is what `unit-macos` uses.
With hc 0.1.23, `make check` and `make integration` passed natively on macOS 26
(ARM64) against the installed copy. hc 0.1.23 starts terminals from the login
environment, so a toolchain selected only by the caller's environment (for
example mise's `RUSTUP_TOOLCHAIN`) is not inherited; `rust-toolchain.toml`
selects it instead.

## CI

GitHub Actions runs these jobs on every push and pull request: `unit` and
`integration` on Linux x86_64; `unit-macos` and `integration-macos` on macOS
ARM64 (`macos-latest`, with fish from Homebrew).
`unit` runs `make check` (with zsh and fish installed, so the prompt-hook
regressions cover all three shells). `integration` runs
`make integration` against a pinned hc release: the workflow downloads the
official herdr-core Linux x86_64 archive for `HC_VERSION` from
`releases.herdr.dev`, verifies its pinned SHA-256 and extracts it;
`integration-macos` does the same with the macOS ARM64 archive. Bump the
version, URLs and checksums together from `https://releases.herdr.dev/core/latest.json`.
A manual dispatch can test another Linux archive by giving its HTTPS URL and
SHA-256.

## Real reboot verification

Before 0.2.0, the Python and Rust prototypes passed real Linux ARM64 reboots
with Codex. The hook-only build (`06fffe5`) passed a real reboot on Raspberry
Pi OS 13 (Linux ARM64) with Bash, hc 0.1.18 and Codex CLI 0.172.0, after
migrating from the monitor version
([#3](https://github.com/kenchan/hc-resume/issues/3)): a running Codex resumed
its exact conversation in the same terminal, a conversation ended with `/exit`
was not resumed, and `/exit` in the resumed conversation closed its record.
Real Claude Code is still unverified. Fixture
tests establish the interface contract, not upstream authentication or
real-agent compatibility.

On an authorized disposable machine/session: enable the hook, confirm the exact
ID in `hc-resume status`, reboot, inspect the original terminal without manually
resuming, then send a new prompt. Distinguish terminal restoration, conversation
selection and agent responsiveness.
