"""Exercise real hc recovery in a separate core; never touches the user's core."""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import shutil
import sys
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tests/reference"))
RESUME = os.environ.get('HC_RESUME_BIN')
HC = os.environ.get('HC_BIN') or shutil.which('hc')
if not HC:
    raise SystemExit('hc is required; set HC_BIN to the executable path')


def main(program='codex'):
    with tempfile.TemporaryDirectory(prefix='hc-resume-integration-') as temp:
        base = Path(temp)
        env = os.environ.copy()
        for key in list(env):
            if key.startswith('HC_'):
                env.pop(key)
        env.update(XDG_CONFIG_HOME=str(base / 'config'), XDG_STATE_HOME=str(base / 'state'),
                   XDG_RUNTIME_DIR=str(base / 'run'), HC_SOCKET=str(base / 'core.sock'))
        Path(env['XDG_RUNTIME_DIR']).mkdir(mode=0o700)
        cfg = base / 'recovery.json'
        state = base / 'records'
        state.mkdir(mode=0o700)
        core_state = base / 'state/herdr-core/default'
        marker = base / 'resumed.jsonl'
        fake = base / program
        fake.write_text('#!/usr/bin/python3\nimport json,sys,time,signal\n'
                        'signal.signal(signal.SIGINT, lambda *_: None)\n'
                        f'with open({str(marker)!r}, "a") as f: f.write(json.dumps(sys.argv[1:])+"\\n")\n'
                        'time.sleep(2)\n')
        fake.chmod(0o700)
        codex_home = base / 'codex-home'
        (codex_home / 'sessions').mkdir(parents=True)
        sid = '11111111-1111-1111-1111-111111111111'
        transcript = codex_home / 'sessions' / f'rollout-{sid}.jsonl'
        transcript.write_text(json.dumps({'type': 'session_meta', 'payload': {
            'id': sid, 'source': 'cli', 'cwd': str(base)}}) + '\n')
        claude_home = base / 'claude-home'
        claude_project = claude_home / 'projects' / '-test'
        claude_project.mkdir(parents=True)
        if program == 'claude':
            transcript = claude_project / f'{sid}.jsonl'
            transcript.write_text(json.dumps({'sessionId': sid, 'cwd': str(base), 'type': 'user', 'isSidechain': False}) + '\n')
        cfg.write_text(json.dumps({'socket': env['HC_SOCKET'], 'core_state': str(core_state),
                                  'codex': str(fake), 'codex_home': str(codex_home),
                                  'claude': str(fake), 'claude_home': str(claude_home), 'shell': ['/bin/bash']}))
        launcher = base / 'shell.py'
        launcher.write_text('import os,sys,runpy\n'
                            f'sys.path.insert(0, {str(ROOT / "tests/reference")!r})\n'
                            f'os.environ["HC_RESUME_CONFIG"]={str(cfg)!r}\n'
                            f'os.environ["HC_RESUME_STATE"]={str(state)!r}\n'
                            f'sys.argv=[{str(ROOT / "tests/reference/hc_resume.py")!r},"shell"]\n'
                            f'runpy.run_path({str(ROOT / "tests/reference/hc_resume.py")!r},run_name="__main__")\n')
        if RESUME:
            launcher.write_text('import os\n'
                                f'os.environ["HC_RESUME_CONFIG"]={str(cfg)!r}\n'
                                f'os.environ["HC_RESUME_STATE"]={str(state)!r}\n'
                                f'os.execv({RESUME!r}, [{RESUME!r}, "shell"])\n')
        core_config = base / 'config/herdr-core'
        core_config.mkdir(parents=True)
        (core_config / 'config.toml').write_text('shell = ["/usr/bin/python3", ' + json.dumps(str(launcher)) + ']\n')

        def hc(*args):
            p = subprocess.run([HC, *args], env=env, capture_output=True, text=True, timeout=20)
            if p.returncode:
                raise RuntimeError(f'hc {args}: {p.stderr} {p.stdout}')
            return p.stdout

        def wait_for(fn):
            for _ in range(100):
                value = fn()
                if value:
                    return value
                time.sleep(0.1)
            raise AssertionError('timed out waiting for test condition')

        try:
            hc('server', 'start')
            hc('run', '--bg', '--keep', '--name', 'recovery-test')
            t = json.loads(hc('get', 'recovery-test'))
            wait_for(lambda: (json.loads(hc('get', t['address'])).get('foreground') or {}).get('name') == 'bash')
            spec = importlib.util.spec_from_file_location('r', ROOT / 'tests/reference/hc_resume.py')
            r = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(r)
            r.STATE = state
            record = {'version': 1, 'terminal': t['address'], 'status': 'active',
                      'core_id': json.loads((core_state / 'core.json').read_text())['id'],
                      'created_ms': t['created_ms'], 'boot': r.boot_id(),
                      'root': r.fingerprint(t['pid']), 'agent': '99999999:0',
                      'session': sid, 'cwd': str(base), 'transcript': str(transcript)}
            # Leave Codex records in legacy format to test backward compatibility.
            if program == 'claude':
                record['program'] = program
            with r.locked():
                r.save(record)
            hc('server', 'stop')
            time.sleep(0.5)
            hc('server', 'start')
            wait_for(lambda: marker.exists())
            hc('keys', t['address'], 'ctrl+c')
            wait_for(lambda: r.read_record(t['address'])['status'] == 'closed')
            expected = ['--resume', sid] if program == 'claude' else ['--no-daemon', 'resume', sid]
            assert json.loads(marker.read_text().splitlines()[0]) == expected
            restored = json.loads(hc('get', t['address']))
            assert restored['created_ms'] == t['created_ms']
            assert restored['state'] == 'live'
            hc('server', 'stop')
            time.sleep(0.5)
            hc('server', 'start')
            time.sleep(3)
            assert len(marker.read_text().splitlines()) == 1, 'session resumed twice'
            print(f'PASS ({program}): isolated hc recovery resumed exact session once; Ctrl+C preserved wrapper; normal exit stayed closed')
        finally:
            # Close only this test core's terminal and server.
            try:
                hc('kill', 'recovery-test')
                hc('server', 'stop')
            except Exception:
                pass


if __name__ == '__main__':
    main()
    main('claude')
