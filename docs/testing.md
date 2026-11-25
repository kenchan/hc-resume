# Testing

## Rust and migration specification

`make check` runs `cargo test --locked`, Python reference tests, rustfmt and
Clippy with warnings denied. Rust 1.100+, Python 3.11+, Linux, Unix sockets and
local process signals are required. The review regressions also compile a small fixture with `cc`. No hc, systemd
session, credentials or agent installation is needed. After dependency download, tests run without network.

`tests/spec/recovery.json` contains 23 shared eligibility/monitor cases. Both
Rust and the frozen Python implementation execute them. `tests/reference/`
retains the original 25 tests plus two shared-case tests. Production Rust tests
cover transcripts, interactive argv, legacy records, private atomic storage,
installer preservation/idempotence/uninstall, shutdown signals, failed launch
claims, and shell fallback. CLI tests use a private fake Unix-socket core.

`tests/regression_test.py` adds four private-RPC regressions for nested harness
ownership, snapshot/registration races, shutdown signals during probes and
bookkeeping errors while an agent is live. Two Rust installer regressions cover
failed installation, interrupted uninstall, and migration-hook deduplication.
These six tests target the seven review findings; they do not expand into a full
combinatorial test matrix.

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

Local validation used Linux ARM64 and hc 0.1.18. Agents are simulated fixtures.
Rust tests and both real-hc integration drivers passed during migration.

## CI

GitHub Actions on Linux runs Rust tests, reference tests, fmt, Clippy and a release
build. Manual integration accepts a trusted Linux x86_64 hc binary URL and SHA-256;
it verifies the checksum before running. Hosted CI has not run before publication.
The workflow intentionally does not guess an hc release download URL.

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
