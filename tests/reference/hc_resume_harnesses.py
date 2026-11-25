"""Harness-specific contracts. Adding a harness must not change recovery logic.

Implement Harness and register an instance in HARNESSES. See docs/adding-harnesses.md.
The registry is explicit: records cannot load code or supply executable commands.
"""
from abc import ABC, abstractmethod
import json
import os
from pathlib import Path
import uuid


class Harness(ABC):
    name: str
    description: str
    home_env: str
    home_key: str
    home_default: str
    hook_filename: str
    reject_nested = True

    def session_id(self, value):
        return str(uuid.UUID(value))

    def check_environment(self, cfg):
        configured = Path(cfg[self.home_key]).resolve()
        actual = Path(os.environ.get(self.home_env, configured)).resolve()
        if actual != configured:
            raise ValueError(f'different {self.name} config directory; ignored')

    def accept_hook(self, payload, environ):
        return payload.get('hook_event_name') == 'SessionStart'

    def hook_file(self, cfg):
        return Path(cfg[self.home_key]) / self.hook_filename

    @abstractmethod
    def owns_process(self, argv):
        """Does this argv belong to the harness, including non-interactive jobs?"""

    @abstractmethod
    def matches(self, argv):
        """Is this an interactive, persistable invocation?"""

    @abstractmethod
    def transcript(self, cfg, session, supplied=None, allow_pending=False):
        """Return (validated path, metadata); pending only during a trusted hook."""

    @abstractmethod
    def resume_argv(self, cfg, session):
        """Return argv for exact-session resume. Never a shell command or prompt."""


class Codex(Harness):
    name = 'codex'
    description = 'Codex CLI; exact conversation resume (real reboot verified)'
    home_env = 'CODEX_HOME'
    home_key = 'codex_home'
    home_default = '.codex'
    hook_filename = 'hooks.json'
    # Codex can have a local app-server descendant with the same executable.
    reject_nested = False

    def owns_process(self, argv):
        return bool(argv) and Path(argv[0]).name == 'codex'

    def matches(self, argv):
        return self.owns_process(argv) and 'exec' not in argv[1:2]

    def accept_hook(self, payload, environ):
        inherited = environ.get('CODEX_THREAD_ID')
        return super().accept_hook(payload, environ) and (
            not inherited or inherited == payload.get('session_id'))

    def transcript(self, cfg, session, supplied=None, allow_pending=False):
        session = self.session_id(session)
        base = (Path(cfg[self.home_key]) / 'sessions').resolve()
        paths = [Path(supplied)] if supplied else base.rglob(f'*{session}.jsonl')
        for path in paths:
            path = path.resolve()
            if not path.is_relative_to(base):
                continue
            try:
                with path.open() as f:
                    first = json.loads(f.readline(1024 * 1024))
                meta = first.get('payload', {})
                if (first.get('type') == 'session_meta' and meta.get('id') == session
                        and meta.get('source') in ('cli', 'vscode')):
                    return path, meta
            except (OSError, ValueError):
                continue
        raise ValueError('no matching interactive Codex transcript')

    def resume_argv(self, cfg, session):
        return [cfg[self.name], '--no-daemon', 'resume', self.session_id(session)]


class Claude(Harness):
    name = 'claude'
    description = 'Claude Code; native/npm launchers (hook contract verified with fixtures)'
    home_env = 'CLAUDE_CONFIG_DIR'
    home_key = 'claude_home'
    home_default = '.claude'
    hook_filename = 'settings.json'

    def owns_process(self, argv):
        if not argv:
            return False
        name = Path(argv[0]).name
        return name == 'claude' or (
            name in ('node', 'nodejs') and len(argv) > 1
            and '/@anthropic-ai/claude-code/' in argv[1] and Path(argv[1]).name == 'cli.js')

    def matches(self, argv):
        if not self.owns_process(argv):
            return False
        args = argv[2:] if Path(argv[0]).name in ('node', 'nodejs') else argv[1:]
        return not any(a == '--no-session-persistence' or a == '--print'
                       or a.startswith('--print=')
                       or (a.startswith('-p') and not a.startswith('--')) for a in args)

    def transcript(self, cfg, session, supplied=None, allow_pending=False):
        session = self.session_id(session)
        base = (Path(cfg[self.home_key]) / 'projects').resolve()
        paths = [Path(supplied)] if supplied else base.glob(f'*/{session}.jsonl')
        for path in paths:
            path = path.resolve()
            if path.parent.parent != base or path.name != f'{session}.jsonl':
                continue
            if allow_pending and not path.exists():
                return path, {}
            try:
                with path.open() as f:
                    for _ in range(100):
                        line = f.readline(1024 * 1024)
                        if not line:
                            break
                        row = json.loads(line)
                        if row.get('sessionId') == session and not row.get('isSidechain', False):
                            return path, {'cwd': row.get('cwd')}
                if allow_pending and path.stat().st_size == 0:
                    return path, {}
            except (OSError, ValueError):
                continue
        raise ValueError('no matching main Claude Code transcript')

    def resume_argv(self, cfg, session):
        return [cfg[self.name], '--resume', self.session_id(session)]


HARNESSES = {h.name: h for h in (Codex(), Claude())}


def get_harness(name):
    try:
        return HARNESSES[name]
    except KeyError:
        raise ValueError(f'unsupported harness: {name}') from None
