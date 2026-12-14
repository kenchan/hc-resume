# hc-resume (archived)

**This project is no longer maintained.** herdr-core restores kept terminals
by itself through [OSC 7577, the Program Resume Protocol](https://www.superlogical.com/rex/docs/build/program-resume):
a program reports how to start it again, and after a reboot, a crash or a core
stop, hc runs that command in the same terminal. Use that instead:

- **Claude Code:** install [Comeback](https://github.com/subils/Comeback), a
  Claude Code plugin that reports `claude --resume <session id>` with OSC 7577.
  Claude Code doesn't report it natively yet
  ([anthropics/claude-code#112408](https://github.com/anthropics/claude-code/issues/112408)).
- **Codex CLI:** 0.176.0 and later report OSC 7577 natively; nothing to install.
- Start the terminal with `hc run --keep` (herdr-core 0.1.23 or later).

## Moving off hc-resume

Run `hc-resume uninstall` before installing Comeback or upgrading Codex to
0.176.0 or later; otherwise hc and hc-resume both resume the same
conversation. Uninstall removes the managed hooks and the herdr-core `shell`
setting; then remove the `hc-resume init` line from your shell configuration
and the binary. Recovery records under `~/.local/state/hc-resume` are no
longer used and can be deleted.

The last release is [v0.3.0](https://github.com/kenchan/hc-resume/releases/tag/v0.3.0).
The code stays available for reference under the MIT license; see [LICENSE](LICENSE).
