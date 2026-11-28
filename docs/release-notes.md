hc-resume 0.2.0 replaces the background monitor with hooks. It restores exact
Codex and Claude Code conversations in kept herdr-core terminals on Linux.

- No monitor and no systemd units. Recovery starts whenever the hc core starts
  again, for example when Herdr reconnects over SSH.
- A new prompt hook, `hc-resume init fish|zsh|bash`, closes a record only when
  the agent exits with status 0. A signal, crash, shutdown or lost terminal keeps
  the record, so that conversation is resumed later.
- Inside hc, Codex must run with `--no-daemon`. Unless you define `codex`
  yourself, the init snippet adds a `codex` function that passes it.
- Linux x86_64 and ARM64 binaries, built on Ubuntu 22.04 with glibc.

Download the archive for your architecture and `SHA256SUMS`, verify it with
`sha256sum --check --ignore-missing SHA256SUMS`, extract it, then run:

```sh
./hc-resume install --dry-run
./hc-resume install
```

Then add one line to your shell configuration:

```sh
hc-resume init fish | source          # ~/.config/fish/config.fish
eval "$(hc-resume init zsh)"          # ~/.zshrc
eval "$(hc-resume init bash)"         # ~/.bashrc
```

Upgrading from 0.1.0: run the new installer as your normal user. It stops,
disables and removes the old `hc-resume.service` and `hc-resume-core.service`
before changing anything else. Existing records stay valid. Without the init
line, records are never closed automatically, so recovery may resume
conversations you ended yourself.

This is alpha software. Codex CLI 0.172.0 passed a real reboot on Linux ARM64
with hc 0.1.18. Real-hc integration passes with hc 0.1.22 on x86_64 (CI) and
ARM64. Real Claude Code has fixture coverage only. Recovery opens a saved
conversation; it does not restore process memory or replay unfinished commands.
See the included README for limitations.
