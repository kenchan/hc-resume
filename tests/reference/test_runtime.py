import importlib.util
import json
import os
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch

import hc_resume as r


class RecoveryTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.old_state = r.STATE
        r.STATE = Path(self.tmp.name)
        self.addCleanup(setattr, r, 'STATE', self.old_state)
        self.record = {'terminal': 't1', 'status': 'active', 'core_id': 'core',
                       'created_ms': 100, 'session': 'id', 'boot': 'old',
                       'root': '10:1', 'agent': '20:2'}
        self.term = {'address': 't1', 'state': 'live', 'keep': True,
                     'created_ms': 100, 'pid': 10,
                     'foreground': {'pid': 10, 'argv': ['/bin/bash']}}

    def test_reboot_and_holder_loss_are_recoverable(self):
        self.assertTrue(r.recovery_eligible(self.record, self.term, 'new', '10:1', 'core'))
        self.assertTrue(r.recovery_eligible(self.record, self.term, 'old', '11:1', 'core'))
        self.assertFalse(r.recovery_eligible(self.record, self.term, 'old', '10:1', 'core'))

    def test_no_repeat_or_cross_core_or_reused_terminal(self):
        for status in ('closed', 'attempting'):
            self.assertFalse(r.recovery_eligible(dict(self.record, status=status), self.term, 'new', '1:2', 'core'))
        self.assertFalse(r.recovery_eligible(self.record, self.term, 'new', '1:2', 'different'))
        self.assertFalse(r.recovery_eligible(self.record, dict(self.term, created_ms=101), 'new', '1:2', 'core'))
        self.assertFalse(r.recovery_eligible(self.record, dict(self.term, keep=False), 'new', '1:2', 'core'))

    def run_monitor(self, boot='old', live_agent=False, shutting=False):
        with patch.object(r, 'rpc', return_value={'terminals': [self.term]}), \
             patch.object(r, 'shutting_down', return_value=shutting), \
             patch.object(r, 'boot_id', return_value=boot), \
             patch.object(r, 'fingerprint', side_effect=lambda pid: '10:1' if pid == 10 else ('20:2' if live_agent else None)):
            r.reconcile()

    def test_normal_exit_is_cleared_after_grace(self):
        r.save(self.record)
        self.run_monitor()
        saved = r.read_record('t1')
        self.assertEqual(saved['status'], 'active')
        saved['missing_since'] = time.time() - 11
        r.save(saved)
        self.run_monitor()
        self.assertEqual(r.read_record('t1')['status'], 'closed')

    def test_reboot_shutdown_and_live_agent_do_not_erase(self):
        for boot, alive, shutting in [('new', False, False), ('old', True, False), ('old', False, True)]:
            r.save(dict(self.record, missing_since=0.1))
            self.run_monitor(boot, alive, shutting)
            self.assertEqual(r.read_record('t1')['status'], 'active')

    def test_missing_foreground_not_treated_as_normal_exit(self):
        r.save(dict(self.record, missing_since=0.1))
        self.term['foreground'] = None
        self.run_monitor()
        self.assertEqual(r.read_record('t1')['status'], 'active')

    def test_explicit_kill_and_keep_off_disable_recovery(self):
        for fields in [{'state': 'finished', 'reason': 'killed'}, {'keep': False}]:
            r.save(self.record)
            self.term.update(fields)
            self.run_monitor()
            self.assertEqual(r.read_record('t1')['status'], 'closed')

    def test_atomic_private_record_and_invalid_terminal(self):
        r.save(self.record)
        self.assertEqual(r.read_record('t1'), self.record)
        self.assertEqual(r.record_path('t1').stat().st_mode & 0o777, 0o600)
        for terminal in ('../x', 'remote/t1', 't1;echo bad'):
            with self.assertRaises(ValueError):
                r.record_path(terminal)

    def test_hook_inside_recovery_wrapper_finds_outer_codex(self):
        r.save(self.record)
        tree = {30: {'ppid': 25}, 25: {'ppid': 20}, 20: {'ppid': 10}}
        with patch.object(r.os, 'getpid', return_value=30), \
             patch.object(r, 'proc', side_effect=lambda pid: tree.get(pid)), \
             patch.object(r, 'fingerprint', return_value='10:1'), \
             patch.object(Path, 'read_bytes', side_effect=lambda: b'/usr/bin/codex\0--no-daemon\0'):
            self.assertEqual(r.hook_agent_in_recovery_shell(self.term)['pid'], 20)
            self.term['foreground']['pid'] = 999
            self.assertIsNone(r.hook_agent_in_recovery_shell(self.term))

    def test_signal_exit_preserves_signal_for_core(self):
        with patch.object(r.signal, 'signal') as set_handler, patch.object(r.os, 'kill') as kill:
            r.exit_by_signal()
            set_handler.assert_called_once_with(r.STOP_SIGNAL, r.signal.SIG_DFL)
            kill.assert_called_once_with(os.getpid(), r.STOP_SIGNAL)

    def test_session_metadata_must_match_and_be_interactive(self):
        sid = '11111111-1111-1111-1111-111111111111'
        base = Path(self.tmp.name) / 'sessions'
        base.mkdir()
        p = base / f'rollout-{sid}.jsonl'
        p.write_text(json.dumps({'type': 'session_meta', 'payload': {'id': sid, 'source': 'cli', 'cwd': '/tmp'}}) + '\n')
        with patch.object(r, 'config', return_value={'codex_home': self.tmp.name}):
            self.assertEqual(r.transcript_for(sid)[0], p)
            p.write_text(json.dumps({'type': 'session_meta', 'payload': {'id': sid, 'source': 'exec'}}) + '\n')
            with self.assertRaises(ValueError):
                r.transcript_for(sid)

    def test_claude_native_and_npm_detection_excludes_print(self):
        self.assertTrue(r.is_agent_argv(['/home/me/.local/bin/claude'], 'claude'))
        self.assertTrue(r.is_agent_argv(['node', '/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js'], 'claude'))
        for args in [['claude', '-p', 'task'], ['claude', '--print=task'],
                     ['claude', '--no-session-persistence'], ['node', '/tmp/cli.js']]:
            self.assertFalse(r.is_agent_argv(args, 'claude'))
        self.assertFalse(r.is_agent_argv(['codex'], 'claude'))

    def test_resume_commands_and_legacy_codex_records(self):
        sid = '11111111-1111-1111-1111-111111111111'
        cfg = {'codex': '/bin/codex', 'claude': '/bin/claude'}
        self.assertEqual(r.resume_command({'session': sid}, cfg), ['/bin/codex', '--no-daemon', 'resume', sid])
        self.assertEqual(r.resume_command({'session': sid, 'program': 'claude'}, cfg), ['/bin/claude', '--resume', sid])
        with self.assertRaises(ValueError):
            r.resume_command({'session': '--continue', 'program': 'claude'}, cfg)

    def test_claude_transcript_pending_then_saved_and_mismatch(self):
        sid = '11111111-1111-1111-1111-111111111111'
        base = Path(self.tmp.name) / 'projects' / '-home-test'
        base.mkdir(parents=True)
        p = base / f'{sid}.jsonl'
        with patch.object(r, 'config', return_value={'claude_home': self.tmp.name}):
            self.assertEqual(r.transcript_for(sid, str(p), 'claude', allow_pending=True)[0], p)
            with self.assertRaises(ValueError):
                r.transcript_for(sid, str(p), 'claude')
            p.write_text(json.dumps({'type': 'file-history-snapshot'}) + '\n' +
                         json.dumps({'sessionId': sid, 'cwd': self.tmp.name, 'isSidechain': False}) + '\n')
            self.assertEqual(r.transcript_for(sid, str(p), 'claude')[1]['cwd'], self.tmp.name)
            p.write_text(json.dumps({'sessionId': 'different'}) + '\n')
            with self.assertRaises(ValueError):
                r.transcript_for(sid, str(p), 'claude')

    def test_claude_subagent_and_outside_transcript_rejected(self):
        sid = '11111111-1111-1111-1111-111111111111'
        with patch.object(r, 'config', return_value={'claude_home': self.tmp.name}):
            for path in [f'{self.tmp.name}/projects/-home/subagents/{sid}.jsonl', f'/tmp/{sid}.jsonl']:
                with self.assertRaises(ValueError):
                    r.transcript_for(sid, path, 'claude', allow_pending=True)

    def test_claude_start_hook_records_before_transcript_exists(self):
        sid = '11111111-1111-1111-1111-111111111111'
        transcript = Path(self.tmp.name) / 'projects' / '-test' / f'{sid}.jsonl'
        cfg = {'socket': '/test.sock', 'claude_home': self.tmp.name}
        t = dict(self.term, foreground={'pid': 20, 'argv': ['/bin/claude']})
        with patch.object(r, 'config', return_value=cfg), \
             patch.dict(os.environ, {'HC_TERMINAL_SOCKET': '/test.sock', 'CLAUDE_CONFIG_DIR': self.tmp.name}), \
             patch.object(r, 'rpc', return_value=t), \
             patch.object(r, 'core_id', return_value='core'), \
             patch.object(r, 'is_ancestor', return_value=True), \
             patch.object(r, 'nested_agent_hook', return_value=False), \
             patch.object(r, 'fingerprint', return_value='20:2'):
            r.register('t1', sid, str(transcript), self.tmp.name, True, 'claude')
        saved = r.read_record('t1')
        self.assertEqual(saved['program'], 'claude')
        self.assertEqual(saved['session'], sid)
        self.assertEqual(saved['status'], 'active')


if __name__ == '__main__':
    unittest.main()
