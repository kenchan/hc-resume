# Changelog

## [v0.4.0](https://github.com/kenchan/hc-resume/compare/v0.3.0...v0.4.0) - 2026-12-11

- Reference hc-resume from PATH instead of copying it by @kenchan in https://github.com/kenchan/hc-resume/pull/18

## [v0.3.0](https://github.com/kenchan/hc-resume/compare/v0.2.1...v0.3.0) - 2026-12-08

- Pin the Rust toolchain and test against hc 0.1.23 by @kenchan in https://github.com/kenchan/hc-resume/pull/16
- Resume agents with the configuration they started with, without a config file by @kenchan in https://github.com/kenchan/hc-resume/pull/15

## [v0.2.1](https://github.com/kenchan/hc-resume/compare/v0.2.0...v0.2.1) - 2026-12-02

- Keep the key order of agent settings files on install by @kenchan in https://github.com/kenchan/hc-resume/pull/13

## [v0.2.0](https://github.com/kenchan/hc-resume/commits/v0.2.0) - 2026-12-01

- Replace the polling monitor with prompt hooks by @kenchan in https://github.com/kenchan/hc-resume/pull/1
- Run the real-hc integration suite in CI by @kenchan in https://github.com/kenchan/hc-resume/pull/2
- Retire the Python reference and prepare 0.2.0 by @kenchan in https://github.com/kenchan/hc-resume/pull/4
- Drop backward-compatibility code before 1.0 by @kenchan in https://github.com/kenchan/hc-resume/pull/5
- Port the Python tests to cargo test by @kenchan in https://github.com/kenchan/hc-resume/pull/6
- Keep recovery from running executables from the recorded workspace by @kenchan in https://github.com/kenchan/hc-resume/pull/7
- Release with tagpr and drop Python from the repository by @kenchan in https://github.com/kenchan/hc-resume/pull/8
- Recover with hooks, the shell extension and hc's API only by @kenchan in https://github.com/kenchan/hc-resume/pull/10
- Support macOS by @kenchan in https://github.com/kenchan/hc-resume/pull/11
- Publish macOS release archives by @kenchan in https://github.com/kenchan/hc-resume/pull/12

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
