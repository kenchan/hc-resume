First public alpha release of hc-resume, a Linux tool that restores exact
Codex and Claude Code conversations in kept herdr-core terminals.

- Native Rust binary; no Python runtime dependency.
- SessionStart hooks, durable recovery records and systemd user services.
- Installer supports dry-run, backups and selective uninstall.
- Linux x86_64 and ARM64 binaries, built on Ubuntu 22.04 with glibc.

Download the archive for your architecture and `SHA256SUMS`, verify it with
`sha256sum --check --ignore-missing SHA256SUMS`, extract it, then run:

```sh
./hc-resume install --dry-run
./hc-resume install --enable
```

Run as your normal user. Review/trust the installed agent hooks. Kept terminals
and user-service startup are required; the included installation guide explains
linger and existing custom shell settings.

This is alpha software. The Rust prototype passed a real Codex reboot test;
Claude has fixture integration coverage but real-agent verification is pending.
Recovery opens a saved conversation; it does not restore process memory or
replay unfinished commands. See the included README for limitations.
