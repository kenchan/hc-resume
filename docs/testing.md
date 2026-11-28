# Testing

## Rust and migration specification

`make check` runs `cargo test --locked`, Python reference tests, rustfmt and
Clippy with warnings denied. Rust 1.100+, Python 3.11+, Linux, Unix sockets and
local process signals are required. The review regressions also compile a small fixture with `cc`
and drive fish, zsh and bash through a pseudo-terminal when they are installed (missing shells are
skipped). No hc, credentials or agent installation is needed. After dependency download, tests run without network.

`tests/spec/recovery.json` has three sections. Both Rust and the frozen Python
implementation execute the 9 `eligibility` cases. The 14 `monitor` cases
describe the retired polling monitor and are executed only by Python. The 8
`settle` cases describe the prompt hook and are executed only by Rust.
`tests/reference/` retains the original 25 tests plus two shared-case tests.
Production Rust tests cover transcripts, interactive argv, legacy records,
private atomic storage, installer preservation/idempotence/uninstall, retiring
version 2 units, shutdown signals, failed launch claims, failed resumed agents,
settling through the real binary, and shell fallback. CLI tests use a private
fake Unix-socket core.

`tests/regression_test.py` has private-RPC regressions for nested harness
ownership and bookkeeping errors while an agent is live, and real-shell
regressions for the `init` snippet: only status 0 closes a record, a later
success does not close a record kept after a signal, other prompt hooks running
first cannot turn a signal into success, and a user-defined `codex` is never
replaced. Another regression checks that registering the same conversation
after a failed recovery attempt makes the record active again. Two Rust installer regressions cover failed installation,
interrupted uninstall, and migration-hook deduplication.

### Intentional differences from the Python reference

The Python reference keeps a polling monitor that closes records when the agent
disappears while a shell stays alive, when the terminal is removed or keep is
disabled, and when a resumed agent ends unless the system is stopping. The Rust
runtime has no monitor. Records close only on exit status 0, from the prompt
hook or the recovery wrapper; a resumed agent that fails keeps its record and
its attempt claim. Records of removed terminals are no longer closed, but they
cannot be resumed because eligibility still checks the core and terminal
identity.

The Python oracle is not installed or imported by the Rust binary. Changes to
behavior should first have a distinguishing regression case; do not silently
change the oracle to accommodate a porting bug.

## Real hc integration

`HC_BIN=/path/to/hc make integration` builds and tests the Rust binary. Tests
create separate config/state/runtime directories and sockets; they never read
production hooks, records or conversations. Set `HC_RESUME_BIN` to an absolute
binary path to test a release build. Python drivers need `/usr/bin/python3`,
`/usr/bin/node`, and `cc`. Directly running the drivers without `HC_RESUME_BIN`
selects the Python reference implementation for comparison.

- `integration_test.py`: exact Codex/Claude resume argv after core stop/start,
  legacy records, stable terminal identity, Ctrl+C handling, normal exit, no repeat.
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

The Python and Rust prototypes passed real Linux ARM64 reboots with Codex:
the same kept terminal and conversation were restored by the native wrapper.
The initial public release adds the reviewed fixes; its validation is automated and does not
imply another host reboot. Real Claude validation is still pending. Fixture tests establish the interface contract, not
upstream authentication or real-agent compatibility.

On an authorized disposable machine/session: enable the hook, confirm the exact
ID in `hc-resume status`, reboot, inspect the original terminal without manually
resuming, then send a new prompt. Distinguish terminal restoration, conversation
selection and agent responsiveness.
