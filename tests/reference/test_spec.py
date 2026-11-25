"""Frozen Python behavior is the oracle for the shared Rust migration cases."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import hc_resume as r

CASES = json.loads((Path(__file__).resolve().parents[1] / 'spec/recovery.json').read_text())

class SharedSpec(unittest.TestCase):
    def test_eligibility(self):
        for c in CASES['eligibility']:
            with self.subTest(c['name']):
                self.assertEqual(r.recovery_eligible(c['record'], c['terminal'], c['boot'], c['root'], c['identity']), c['expected'])

    def test_monitor(self):
        for c in CASES['monitor']:
            with self.subTest(c['name']), tempfile.TemporaryDirectory() as temp, \
                 patch.object(r, 'STATE', Path(temp)), \
                 patch.object(r, 'rpc', return_value={'terminals': [c['terminal']] if c['terminal'] else []}), \
                 patch.object(r, 'shutting_down', return_value=False), \
                 patch.object(r, 'boot_id', return_value=c['boot']), \
                 patch.object(r.time, 'time', return_value=c['time']), \
                 patch.object(r, 'fingerprint', side_effect=lambda pid: c['root'] if pid == 10 else ('20:2' if c['alive'] else None)):
                r.save(c['record'])
                r.reconcile()
                saved = r.read_record('t1')
                self.assertEqual(saved['status'], c['status'])
                self.assertEqual(saved.get('missing_since'), c['missing_since'])
