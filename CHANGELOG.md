# Changelog

## 0.2.0 — Hook-only recovery (alpha)

- Agent executables must be absolute paths. The installer stores `--codex`/`--claude`
  as absolute paths and ignores relative `PATH` entries; recovery refuses a
  relative path, which would resolve inside the recorded workspace. A `shell`
  path containing a slash is resolved before recovery changes directory.
- Removed the polling monitor and both systemd user units. Nothing runs in the
  background; recovery starts whenever the hc core starts again.
- New `hc-resume init fish|zsh|bash` prompt hook and `hc-resume settle`: a
  record closes only when the agent exits with status 0. Signals, crashes,
  shutdowns and lost terminals keep it, even after later successful commands.
- A resumed agent that fails keeps its record; a failure within 30 seconds
  keeps the attempt claim so it is not retried.
- Registering the same conversation after a failed attempt makes the record
  active again.
- The init snippet defines `codex` with `--no-daemon` inside hc unless a
  `codex` function or alias already exists (`--no-codex` to skip).
- No upgrade path from 0.1.0: run its `hc-resume uninstall` first, then
  install this version. `--enable`, `--hc` and the `daemon` subcommand are
  gone.
- Real-shell regressions for fish, zsh and bash, and a real-hc integration test
  for the prompt hook.
- Removed the frozen Python reference, and ported the process regressions and
  real-hc integration drivers to `cargo test`; tests no longer need Python.
- Dropped compatibility with the unpublished Python prototype: records without
  a `program` field are no longer resumed as Codex, and reinstalling always
  writes the generated hook command instead of keeping an older managed one.
  Backward compatibility is not kept before 1.0.0.
- Codex passed a real reboot on Linux ARM64 after migrating from the monitor
  version. Real Claude Code verification is still pending.

## 0.1.0 — Initial public release (alpha)

- Linux-native Rust runtime and installer for herdr-core kept terminals.
- Exact-session Codex and Claude Code recovery, with compatible legacy records.
- SessionStart hooks, private durable records and a systemd user monitor.
- Process ownership checks, shutdown protection and recovery-attempt claiming.
- Installation dry-run, staged writes, backups and retryable selective uninstall.
- Preserve trusted migration hooks without duplicate registration.
- Frozen Python reference, shared behavior cases, and focused review regressions.
- Isolated real-hc integration fixtures; the Rust prototype also passed a real
  host reboot with Codex. Real Claude verification remains pending.
- Linux x86_64/ARM64 release builds, archives and SHA-256 checksums.

The internal 0.2.x development labels were never public releases. Their changes
are included in this first public version, 0.1.0.
