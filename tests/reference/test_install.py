import contextlib
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import hc_resume_install as install


class InstallerTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix='hc installer ')
        self.addCleanup(self.tmp.cleanup)
        self.user_home = Path(self.tmp.name)
        self.source = Path(__file__).resolve().parent
        self.env = patch.dict(os.environ, {}, clear=True)
        self.env.start()
        self.addCleanup(self.env.stop)

    def plan(self, agents=('codex', 'claude')):
        return install.plan_install(self.user_home, self.source, agents,
                                    {'hc': '/usr/bin/true', 'codex': '/opt/codex', 'claude': '/opt/claude'})

    def apply(self, plan):
        with contextlib.redirect_stdout(io.StringIO()):
            install.apply_plan(*plan)

    def test_dry_run_creates_no_files(self):
        plan = self.plan()
        with contextlib.redirect_stdout(io.StringIO()):
            install.apply_plan(*plan, dry_run=True)
        self.assertEqual(list(self.user_home.iterdir()), [])

    def test_install_preserves_hooks_settings_and_reinstall_is_idempotent(self):
        path = self.user_home / '.claude/settings.json'
        path.parent.mkdir()
        original = {'model': 'my-model', 'hooks': {'SessionStart': [{'hooks': [{'type': 'command', 'command': 'existing-hook'}]}]}}
        path.write_text(json.dumps(original))
        self.apply(self.plan())
        first = path.read_text()
        self.apply(self.plan())
        self.assertEqual(path.read_text(), first)
        self.assertEqual(json.loads(first)['model'], 'my-model')
        commands = [h['command'] for g in json.loads(first)['hooks']['SessionStart'] for h in g['hooks']]
        self.assertEqual(len(commands), 2)
        self.assertIn('existing-hook', commands)
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)

    def test_uninstall_removes_only_managed_entries(self):
        self.apply(self.plan())
        core = self.user_home / '.config/herdr-core/config.toml'
        core.write_text(core.read_text() + '\nnotes = false\n')
        hooks = self.user_home / '.codex/hooks.json'
        doc = json.loads(hooks.read_text())
        doc['custom'] = 'keep me'
        doc['hooks']['SessionStart'].append({'hooks': [{'command': 'my-hook', 'type': 'command'}]})
        hooks.write_text(json.dumps(doc))
        state = self.user_home / '.local/state/hc-resume'
        changes, removed = install.plan_uninstall(state / 'install.json')
        self.apply((changes, state))
        self.assertIn('notes = false', core.read_text())
        self.assertNotIn('shell =', core.read_text())
        self.assertEqual(json.loads(hooks.read_text())['custom'], 'keep me')
        self.assertEqual(json.loads(hooks.read_text())['hooks']['SessionStart'], [{'hooks': [{'command': 'my-hook', 'type': 'command'}]}])
        self.assertNotIn(state, removed)

    def test_existing_shell_rejected_before_writes(self):
        core = self.user_home / '.config/herdr-core/config.toml'
        core.parent.mkdir(parents=True)
        core.write_text('shell = ["zsh"]\n')
        with self.assertRaisesRegex(ValueError, 'custom shell'):
            self.plan()
        self.assertFalse((self.user_home / '.local').exists())
        self.assertEqual(core.read_text(), 'shell = ["zsh"]\n')

    def test_subset_install_does_not_forget_previous_harness(self):
        self.apply(self.plan())
        self.apply(self.plan(('claude',)))
        state = self.user_home / '.local/state/hc-resume/install.json'
        self.assertEqual(len(json.loads(state.read_text())['hooks']), 2)

    def test_spaces_and_systemd_specifiers_are_quoted(self):
        plan, _ = self.plan()
        unit = plan[self.user_home / '.config/systemd/user/hc-resume.service'][0]
        self.assertIn('ExecStart="', unit)
        self.assertEqual(install.systemd_quote('/a%name/b'), '"/a%%name/b"')
        self.assertIn("'", plan[self.user_home / '.local/bin/hc-resume'][0])

    def test_explicit_binary_override_and_private_state(self):
        self.apply(self.plan())
        plan = install.plan_install(self.user_home, self.source, ['codex'],
                                    {'hc': '/usr/bin/true', 'codex': '/new/path/codex'})
        self.apply(plan)
        cfg = json.loads((self.user_home / '.config/hc-resume/config.json').read_text())
        self.assertEqual(cfg['codex'], '/new/path/codex')
        self.assertEqual((self.user_home / '.local/state/hc-resume').stat().st_mode & 0o777, 0o700)


if __name__ == '__main__':
    unittest.main()
