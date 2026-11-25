"""Real hc + real hook subprocesses; only Claude itself is simulated.

The fixture emits the documented SessionStart JSON and runs the installed hook
command. No registration functions, process ancestry, RPC or records are mocked.
Requires cc, node and hc; uses a private core/config/socket/state directory.
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import shutil
import sys
import time

RESUME = [os.environ['HC_RESUME_BIN']] if os.environ.get('HC_RESUME_BIN') else [sys.executable, str(Path(__file__).resolve().parents[2] / 'tests/reference/hc_resume.py')]
ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tests/reference"))
HC = os.environ.get('HC_BIN') or shutil.which('hc')
if not HC:
    raise SystemExit('hc is required; set HC_BIN to the executable path')

NATIVE = r'''
#include <stdlib.h>
#include <unistd.h>
#include <sys/wait.h>
int main(int argc, char **argv) {
    char **args = calloc(argc + 3, sizeof(char *));
    args[0] = "/usr/bin/python3";
    args[1] = getenv("CLAUDE_FIXTURE_HELPER");
    for (int i = 1; i < argc; ++i) args[i + 1] = argv[i];
    pid_t child = fork();
    if (child == 0) { execv(args[0], args); _exit(127); }
    if (child < 0) return 125;
    int status;
    if (waitpid(child, &status, 0) < 0) return 126;
    return WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
}
'''

HELPER = r'''
import json,os,shlex,subprocess,sys,time
from pathlib import Path
base=Path(os.environ['CLAUDE_FIXTURE_BASE'])
args=sys.argv[1:]
terminal=os.environ['HC_TERMINAL_ID']
resuming='--resume' in args
sid=args[args.index('--resume')+1] if resuming else args[args.index('--session-id')+1]
settings=json.loads((base/'settings.json').read_text())
command=next(h['command'] for g in settings['hooks']['SessionStart'] for h in g['hooks'] if 'hook --agent claude' in h['command'])

def event(kind, **data):
    fd=os.open(base/'events.jsonl',os.O_WRONLY|os.O_CREAT|os.O_APPEND,0o600)
    os.write(fd,(json.dumps(dict(kind=kind,terminal=terminal,**data))+'\n').encode())
    os.close(fd)

def start(sid, source):
    transcript=base/'claude/projects/-test'/f'{sid}.jsonl'
    payload={'hook_event_name':'SessionStart','session_id':sid,'transcript_path':str(transcript),
             'cwd':str(base),'source':source,'model':'fixture'}
    p=subprocess.run(shlex.split(command),input=json.dumps(payload),text=True,capture_output=True,timeout=5)
    event('hook', session=sid, source=source, code=p.returncode, stdout=p.stdout, stderr=p.stderr)
    transcript.write_text(json.dumps({'type':'user','sessionId':sid,'cwd':str(base),'isSidechain':False})+'\n')

start(sid,'resume' if resuming else 'startup')
if '--nested' in args:
    sys.exit(0)
if resuming:
    event('resume',session=sid,argv=args)
else:
    # A second agent under this process inherits HC_TERMINAL_ID; it must NOT
    # overwrite the actual foreground session.
    nested=subprocess.run([str(base/'claude-bin/claude'),'--nested','--session-id',
                           '99999999-9999-4999-8999-999999999999'],timeout=8)
    event('nested_finished',code=nested.returncode)
while not (base/f'exit-{terminal}').exists():
    switch=base/f'switch-{terminal}'
    if switch.exists():
        sid=switch.read_text().strip()
        switch.unlink()
        start(sid,'resume')
        event('switched',session=sid)
    time.sleep(0.1)
'''


def main():
    with tempfile.TemporaryDirectory(prefix='hc-claude-hook-') as tmp:
        base = Path(tmp)
        cfg = base / 'config.json'
        state = base / 'records'
        (base / 'claude/projects/-test').mkdir(parents=True)
        (base / 'claude-bin').mkdir()
        (base / 'runtime').mkdir(mode=0o700)
        helper = base / 'helper.py'
        helper.write_text(HELPER)
        source = base / 'fixture.c'
        source.write_text(NATIVE)
        native = base / 'claude-bin/claude'
        subprocess.run(['cc', str(source), '-o', str(native)], check=True)
        node_script = base / 'node_modules/@anthropic-ai/claude-code/cli.js'
        node_script.parent.mkdir(parents=True)
        node_script.write_text("const {spawn}=require('child_process');\n"
                              "const p=spawn('/usr/bin/python3',[process.env.CLAUDE_FIXTURE_HELPER,...process.argv.slice(2)],{stdio:'inherit'});\n"
                              "p.on('exit',(code)=>process.exit(code??1));\n")
        # Self-contained hook configuration: never read the user's Claude settings.
        import shlex
        command = shlex.join([*RESUME, 'hook', '--agent', 'claude'])
        (base / 'settings.json').write_text(json.dumps({'hooks': {'SessionStart': [
            {'hooks': [{'type': 'command', 'command': command, 'timeout': 5}]}]}}))
        core_state = base / 'state/herdr-core/default'
        cfg.write_text(json.dumps({'socket': str(base / 'core.sock'), 'core_state': str(core_state),
                                  'claude': str(native), 'claude_home': str(base / 'claude'),
                                  'shell': ['/bin/bash']}))
        env = {k: v for k, v in os.environ.items() if not k.startswith('HC_')}
        env.update(XDG_CONFIG_HOME=str(base / 'config'), XDG_STATE_HOME=str(base / 'state'),
                   XDG_RUNTIME_DIR=str(base / 'runtime'), HC_SOCKET=str(base / 'core.sock'),
                   HC_RESUME_STATE=str(state), HC_RESUME_CONFIG=str(cfg),
                   CLAUDE_CONFIG_DIR=str(base / 'claude'), CLAUDE_FIXTURE_BASE=str(base),
                   CLAUDE_FIXTURE_HELPER=str(helper))
        core_config = base / 'config/herdr-core'
        core_config.mkdir(parents=True)
        (core_config / 'config.toml').write_text('shell = ' + json.dumps(
            [*RESUME, 'shell']) + '\n')

        def hc(*args):
            p = subprocess.run([HC, *args], env=env, capture_output=True, text=True, timeout=15)
            if p.returncode:
                raise RuntimeError(f'hc {args}: {p.stderr} {p.stdout}')
            return p.stdout

        def events():
            try:
                return [json.loads(line) for line in (base / 'events.jsonl').read_text().splitlines()]
            except FileNotFoundError:
                return []

        def record(tid):
            try:
                return json.loads((state / f'{tid}.json').read_text())
            except FileNotFoundError:
                return {}

        def wait_for(fn):
            for _ in range(150):
                if fn():
                    return
                time.sleep(0.1)
            raise AssertionError('condition timed out; events=' + json.dumps(events()))

        names = []
        try:
            hc('server', 'start')
            terminals = []
            for name, cmd, keep, sid in [
                ('native', [str(native)], True, '11111111-1111-4111-8111-111111111111'),
                ('npm', ['/usr/bin/node', str(node_script)], True, '33333333-3333-4333-8333-333333333333'),
                ('print', [str(native), '-p'], True, '44444444-4444-4444-8444-444444444444'),
                ('not-kept', [str(native)], False, '55555555-5555-4555-8555-555555555555'),
            ]:
                hc('run', '--bg', '--no-parent', '--name', name, *(['--keep'] if keep else []),
                   '--', *cmd, '--session-id', sid)
                names.append(name)
                t = json.loads(hc('get', name))
                terminals.append((name, t, sid))
            wait_for(lambda: sum(e['kind'] == 'nested_finished' for e in events()) == 4)
            for name, t, sid in terminals:
                rec = record(t['address'])
                if name in ('native', 'npm'):
                    assert rec['session'] == sid, (name, rec, events())
                    assert rec['program'] == 'claude' and rec['status'] == 'active'
                else:
                    assert not rec, (name, rec)
            print('PASS: native/npm startup hooks record exact IDs; nested, print, non-keep sessions excluded', flush=True)
            # Verify /resume inside the same process updates the saved ID.
            tid = terminals[0][1]['address']
            switched = '22222222-2222-4222-8222-222222222222'
            (base / f'switch-{tid}').write_text(switched)
            wait_for(lambda: record(tid).get('session') == switched)
            # Kill only the excluded fixtures so they do not interfere in recovery.
            hc('kill', 'print')
            hc('kill', 'not-kept')
            hc('server', 'stop')
            time.sleep(0.5)
            hc('server', 'start')
            wait_for(lambda: sum(e['kind'] == 'resume' for e in events()) == 2)
            resumed = [e for e in events() if e['kind'] == 'resume']
            assert {e['session'] for e in resumed} == {switched, terminals[1][2]}, events()
            for e in resumed:
                assert e['argv'] == ['--resume', e['session']]
                # Hook ran beneath the real recovery wrapper, not only initial CLI.
                assert any(x['kind'] == 'hook' and x['source'] == 'resume' and
                           x['terminal'] == e['terminal'] and 'recorded claude' in x['stderr']
                           for x in events()), events()
                (base / f"exit-{e['terminal']}").touch()
            wait_for(lambda: all(record(e['terminal']).get('status') == 'closed' for e in resumed))
            hc('server', 'stop')
            time.sleep(0.5)
            hc('server', 'start')
            time.sleep(2)
            assert sum(e['kind'] == 'resume' for e in events()) == 2
            print('PASS: session switch, real hook through recovery wrapper, exact resume arguments, no duplicate resume', flush=True)
            assert all(e.get('stdout', '') == '' for e in events() if e['kind'] == 'hook')
        finally:
            for name in names:
                try:
                    hc('kill', name)
                except Exception:
                    pass
            try:
                hc('server', 'stop')
            except Exception:
                pass


if __name__ == '__main__':
    main()
