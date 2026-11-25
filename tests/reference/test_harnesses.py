import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import hc_resume as runtime
from hc_resume_harnesses import Harness, HARNESSES, get_harness


class ExampleHarness(Harness):
    """Contract fixture: proves another harness needs no runtime branch."""
    name = 'example'
    description = 'test fixture, not a supported product'
    home_env = 'EXAMPLE_CONFIG_DIR'
    home_key = 'example_home'
    home_default = '.example'
    hook_filename = 'hooks.json'

    def session_id(self, value):
        if not value.startswith('conversation_') or '/' in value:
            raise ValueError('invalid example session')
        return value

    def owns_process(self, argv):
        return bool(argv) and Path(argv[0]).name == self.name

    def matches(self, argv):
        return self.owns_process(argv) and '--batch' not in argv

    def transcript(self, cfg, session, supplied=None, allow_pending=False):
        return Path(cfg[self.home_key]) / self.session_id(session), {'cwd': '/tmp'}

    def resume_argv(self, cfg, session):
        return [cfg[self.name], '--continue-id', self.session_id(session)]


class HarnessContractTests(unittest.TestCase):
    def test_third_harness_dispatch_requires_no_runtime_change(self):
        with patch.dict(HARNESSES, {'example': ExampleHarness()}), \
             patch.object(runtime, 'config', return_value={'example_home': '/tmp/example'}):
            self.assertTrue(runtime.is_agent_argv(['/bin/example'], 'example'))
            self.assertFalse(runtime.is_agent_argv(['/bin/example', '--batch'], 'example'))
            self.assertEqual(runtime.transcript_for('conversation_123', program='example')[0], Path('/tmp/example/conversation_123'))
            self.assertEqual(runtime.resume_command({'program': 'example', 'session': 'conversation_123'}, {'example': '/bin/example'}), ['/bin/example', '--continue-id', 'conversation_123'])

    def test_record_cannot_select_arbitrary_code(self):
        with self.assertRaises(ValueError):
            get_harness('os.system')

    def test_every_builtin_exposes_install_contract(self):
        for name, harness in HARNESSES.items():
            with self.subTest(name=name):
                self.assertEqual(harness.name, name)
                self.assertTrue(harness.description)
                self.assertTrue(harness.accept_hook({'hook_event_name': 'SessionStart'}, {}))
                self.assertFalse(harness.accept_hook({'hook_event_name': 'Stop'}, {}))
                self.assertEqual(harness.hook_file({harness.home_key: '/tmp/example'}).parent, Path('/tmp/example'))


if __name__ == '__main__':
    unittest.main()
