# Working on hc-resume

hc-resume restores exact coding-agent conversations in kept **herdr-core**
terminals. It is independent of the older Herdr TUI and requires no Mobile app
changes. The runtime and installer are Rust; Linux and macOS are supported.

## Code and behavior

- `src/runtime.rs`: process ownership, hooks, settling, recovery and signals.
- `src/shell_init.rs`: the fish/zsh/bash prompt hook printed by `hc-resume init`.
- `src/harness.rs`: Codex/Claude recognition, transcripts and resume arguments.
- `src/store.rs`: private records, locking and durable writes.
- `src/install.rs`, `src/main.rs`: installation and CLI.
- `tests/spec/recovery.json`: data-driven recovery eligibility and settle cases.

Read the relevant code and tests before changing behavior. Keep harness-specific
rules in the harness adapter. Add or change a spec case together with any
intentional behavior change.

## Recovery invariants

- Resume a validated exact conversation ID, never the latest conversation in a
  directory. Build argv directly; records must not supply executable commands.
- Use only agent hooks, the shell extension (`init` snippet, recovery wrapper)
  and hc's API; no `/proc` or other OS-specific process inspection.
- Bind records to hc's core ID, the terminal address and its `created_ms`, and
  the root token the recovery wrapper exports for its shell (`HC_RESUME_ROOT`).
  Store records under their core ID. PID or terminal-address equality alone is
  insufficient.
- Recover only kept terminals whose main interactive agent did not exit
  deliberately. Agents started inside another agent are out of scope; a
  cross-harness agent or a Claude started while the owner stays in the
  foreground must not replace the owner's record, while conversation switches
  within the owning agent and new top-level agents continue to work.
- Claim an attempt durably before launching. Do not introduce unbounded retries.
- Close a record only on evidence of a deliberate exit: exit status 0 seen by
  the prompt hook or by the recovery wrapper. Decide once per agent exit; a
  later successful command must not close a record kept after another status.
  Nothing runs in the background, so do not reintroduce shutdown detection.
- Preserve recovery records during shutdown, including signals received while
  locks wait. Never replace a user-defined `codex` function or alias.
- After spawning an agent, keep supervising it despite bookkeeping failures.
  Never open a fallback shell while abandoning a live child.
- Preserve unrelated settings and trusted hooks. Installation must not publish
  references to missing executables; interrupted uninstall must remain retryable.

## Validation

Use Rust 1.100+ on Linux or macOS. Process fixtures also need `cc`. Keep both
platforms working: no OS-specific paths, `/proc` or per-OS process APIs.
Choose checks for the behavior affected:

| Change | Command |
| --- | --- |
| Installer | `cargo test --locked --test install` |
| Recovery rules and records | `cargo test --locked --test spec` |
| CLI and wrapper | `cargo test --locked --test cli` |
| Process ownership and concurrency | `cargo test --locked --test regression` |
| Prompt hook in real shells | `cargo test --locked --test prompt_hook` |
| Full local checks before release or for broad changes | `make check` |
| Recovery, hooks or process lifecycle with real hc | `HC_BIN=/path/to/hc make integration` |

Integration tests (`tests/integration.rs`, ignored by plain `cargo test`) use
isolated cores and simulated agents, and require `node` on PATH. See [testing details](docs/testing.md).
Add the smallest regression that distinguishes a bug from correct behavior;
combine related scenarios when clear. Avoid tests that mirror implementation
or enumerate unrelated combinations. Documentation-only edits need no runtime
tests. Stop repeating successful checks unless something changes. Report fixture
tests, real-agent reboot tests and hosted CI results separately.

## Private data and live installations

Use synthetic IDs, temporary configuration/state and private sockets for tests.
Never commit real conversation records, user hook settings, credentials, personal
absolute paths, backups or build artifacts; synthetic fixtures are welcome.
Do not use the user's live core as a test fixture. Change live services or reboot
only when included in the user's task; preserve records and back up replaced
files. Running wrappers may keep the older binary until their next start.
Respect the agent's normal permissions and hook-trust policy; do not add bypasses.

## Releases

Follow [the release procedure](docs/releasing.md): tagpr keeps a release pull
request open, and merging it makes `.github/workflows/tagpr.yml` tag, build and
publish. Do not build, tag or upload releases by hand, and do not hand-edit
version numbers or CHANGELOG.md outside the release pull request.
`.github/scripts/build-release.sh` remaps builder paths, packages explicit
release inputs and collects dependency/Rust license notices. Its path check
covers the builder's home, Cargo home and checkout paths, not every possible
secret. Review new license expressions rather than removing the check. The
project is MIT; dependency components retain their own licenses. A configured
workflow is not evidence of a successful publication.
