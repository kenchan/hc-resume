# Testing

## Rust tests and regressions

`make check` runs `cargo test --locked`, the process regressions, rustfmt and
Clippy with warnings denied. Rust 1.100+, Python 3.11+, Linux, Unix sockets and
local process signals are required. The regressions also compile a small fixture with `cc`
and drive fish, zsh and bash through a pseudo-terminal when they are installed (missing shells are
skipped). No hc, credentials or agent installation is needed. After dependency download, tests run without network.

`tests/spec/recovery.json` holds 9 `eligibility` cases (may a recreated
terminal resume its record) and 8 `settle` cases (does a prompt close a
record). Production Rust tests cover transcripts, interactive argv, records without a harness,
private atomic storage, installer preservation/idempotence/uninstall, shutdown signals, failed launch claims, failed resumed agents,
settling through the real binary, and shell fallback. CLI tests use a private
fake Unix-socket core.

`tests/regression_test.py` has private-RPC regressions for nested harness
ownership and bookkeeping errors while an agent is live, and real-shell
regressions for the `init` snippet: other prompt hooks running
first cannot turn a signal into success, and a user-defined `codex` is never
replaced. `tests/prompt_hook.rs` drives the same shells from `cargo test`
(through `openpty`, without extra crates): only status 0 closes a record, and a
later success does not close a record kept after a signal. Another regression checks that registering the same conversation
after a failed recovery attempt makes the record active again. Two Rust installer regressions cover failed installation,
interrupted uninstall, and replacing stale or duplicate managed hooks.

Before 0.2.0, a frozen Python prototype under `tests/reference/` served as a
migration oracle; it was removed once the runtime diverged from it (see the git
history for its last version).

## Real hc integration

`HC_BIN=/path/to/hc make integration` builds and tests the Rust binary. Tests
create separate config/state/runtime directories and sockets; they never read
production hooks, records or conversations. Set `HC_RESUME_BIN` to an absolute
binary path to test a release build; the drivers require it. They also need
`/usr/bin/python3`, `/usr/bin/node`, and `cc`.

- `integration_test.py`: exact Codex/Claude resume argv after core stop/start,
  stable terminal identity, Ctrl+C handling, normal exit, no repeat.
- `claude_hook_integration_test.py`: actual hook subprocess/stdin JSON, native/npm
  ancestry, simultaneous sessions, pending transcripts, nested/print/non-kept
  exclusions, session switching and recovery-wrapper hooks.
- `prompt_hook_integration_test.py`: kept terminals that run the recovery wrapper
  and bash with the `init` snippet; a status 0 exit closes its record, a signaled
  agent keeps its record after a later successful command, and only that
  conversation is resumed after a core restart. Requires `/bin/bash`.

Local validation used Linux ARM64 and hc 0.1.18. Agents are simulated fixtures.
Rust tests and both real-hc integration drivers passed during migration. The
prompt-hook change was validated with all three drivers against the official
hc 0.1.22 Linux ARM64 release inside a Debian container (`rust:1.100-bookworm`
with zsh, fish and nodejs added).

## CI

GitHub Actions on Linux x86_64 runs two jobs on every push and pull request.
`unit` runs `make check` (with zsh and fish installed, so the prompt-hook
regressions cover all three shells) and a release build. `integration` runs
`make integration` against a pinned hc release: the workflow downloads the
official herdr-core Linux x86_64 archive for `HC_VERSION` from
`releases.herdr.dev`, verifies its pinned SHA-256 and extracts it. Bump the
version, URL and checksum together from `https://releases.herdr.dev/core/latest.json`.
A manual dispatch can test another archive by giving its HTTPS URL and SHA-256.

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
