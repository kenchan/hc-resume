# Changelog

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
