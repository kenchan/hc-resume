"""Real hc + real bash prompt hook + real hooks; only Claude itself is simulated.

A kept terminal runs the recovery wrapper, which hands over to bash with the
`hc-resume init bash` snippet. A deliberate exit (status 0) must close the
record; a signal must keep it even after a later successful command, and only
that conversation is resumed after the core restarts. Uses a private core.
"""
import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import subprocess
import tempfile
import time

RESUME = os.environ.get('HC_RESUME_BIN')
HC = os.environ.get('HC_BIN') or shutil.which('hc')
if not RESUME or not HC:
    raise SystemExit('HC_RESUME_BIN and hc (or HC_BIN) are required')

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
    int status;
    if (waitpid(child, &status, 0) < 0) return 126;
    return WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
}
'''

HELPER = r'''
import json, os, shlex, subprocess, sys, time
from pathlib import Path
base = Path(os.environ['CLAUDE_FIXTURE_BASE'])
args = sys.argv[1:]
resuming = '--resume' in args
sid = args[args.index('--resume' if resuming else '--session-id') + 1]
transcript = base / 'claude/projects/-test' / f'{sid}.jsonl'
payload = {'hook_event_name': 'SessionStart', 'session_id': sid, 'transcript_path': str(transcript),
           'cwd': str(base), 'source': 'resume' if resuming else 'startup'}
subprocess.run(shlex.split(os.environ['HOOK_COMMAND']), input=json.dumps(payload), text=True, timeout=10)
transcript.write_text(json.dumps({'type': 'user', 'sessionId': sid, 'cwd': str(base), 'isSidechain': False}) + '\n')
(base / f'pid-{sid}').write_text(str(os.getpid()))
with open(base / 'events.jsonl', 'a') as f:
    f.write(json.dumps({'kind': 'resume' if resuming else 'start', 'session': sid}) + '\n')
while not (base / f'exit-{sid}').exists():
    time.sleep(0.1)
'''

DELIBERATE = '11111111-1111-4111-8111-111111111111'
SIGNALED = '22222222-2222-4222-8222-222222222222'


def main():
    with tempfile.TemporaryDirectory(prefix='hc-prompt-hook-') as tmp:
        base = Path(tmp)
        state = base / 'records'
        (base / 'claude/projects/-test').mkdir(parents=True)
        (base / 'bin').mkdir()
        (base / 'runtime').mkdir(mode=0o700)
        helper = base / 'helper.py'
        helper.write_text(HELPER)
        (base / 'fixture.c').write_text(NATIVE)
        native = base / 'bin/claude'
        subprocess.run(['cc', str(base / 'fixture.c'), '-o', str(native)], check=True)
        rc = base / 'bashrc'
        rc.write_text(f'eval "$({shlex.quote(RESUME)} init bash --no-codex)"\n')
        cfg = base / 'config.json'
        cfg.write_text(json.dumps({'socket': str(base / 'core.sock'),
                                   'core_state': str(base / 'state/herdr-core/default'),
                                   'claude': str(native), 'claude_home': str(base / 'claude'),
                                   'shell': ['/bin/bash', '--rcfile', str(rc), '-i']}))
        env = {k: v for k, v in os.environ.items() if not k.startswith(('HC_', 'CLAUDE_', 'CODEX_'))}
        env.update(XDG_CONFIG_HOME=str(base / 'config'), XDG_STATE_HOME=str(base / 'state'),
                   XDG_RUNTIME_DIR=str(base / 'runtime'), HC_SOCKET=str(base / 'core.sock'),
                   HC_RESUME_STATE=str(state), HC_RESUME_CONFIG=str(cfg),
                   CLAUDE_CONFIG_DIR=str(base / 'claude'), CLAUDE_FIXTURE_BASE=str(base),
                   CLAUDE_FIXTURE_HELPER=str(helper),
                   HOOK_COMMAND=shlex.join([RESUME, 'hook', '--agent', 'claude']))
        core_config = base / 'config/herdr-core'
        core_config.mkdir(parents=True)
        (core_config / 'config.toml').write_text('shell = ' + json.dumps([RESUME, 'shell']) + '\n')

        def hc(*args):
            p = subprocess.run([HC, *args], env=env, capture_output=True, text=True, timeout=15)
            if p.returncode:
                raise RuntimeError(f'hc {args}: {p.stderr} {p.stdout}')
            return p.stdout

        def events():
            try:
                return [json.loads(x) for x in (base / 'events.jsonl').read_text().splitlines()]
            except FileNotFoundError:
                return []

        def record(tid):
            try:
                return json.loads((state / f'{tid}.json').read_text())
            except FileNotFoundError:
                return {}

        def wait_for(fn, what):
            for _ in range(150):
                if fn():
                    return
                time.sleep(0.1)
            raise AssertionError(f'timed out: {what}; events={events()}')

        def foreground(name):
            return (json.loads(hc('get', name)).get('foreground') or {}).get('name')

        names = ['deliberate', 'signaled']
        try:
            hc('server', 'start')
            tids = {}
            for name, sid in zip(names, [DELIBERATE, SIGNALED]):
                hc('run', '--bg', '--keep', '--no-parent', '--name', name)
                wait_for(lambda: foreground(name) == 'bash', f'{name} shell')
                tids[name] = json.loads(hc('get', name))['address']
                hc('send', name, f'{native} --session-id {sid}')
                wait_for(lambda: record(tids[name]).get('session') == sid, f'{name} recorded')
                assert record(tids[name])['status'] == 'active'

            (base / f'exit-{DELIBERATE}').touch()
            wait_for(lambda: record(tids['deliberate']).get('status') == 'closed', 'deliberate exit closed')

            os.kill(int((base / f'pid-{SIGNALED}').read_text()), signal.SIGTERM)
            wait_for(lambda: record(tids['signaled']).get('agent_exit') == 143, 'signal remembered')
            hc('send', 'signaled', 'true')
            time.sleep(1)
            assert record(tids['signaled'])['status'] == 'active', record(tids['signaled'])
            print('PASS: real prompt hook closes a deliberate exit and keeps a signaled one after a later success', flush=True)

            hc('server', 'stop')
            time.sleep(0.5)
            hc('server', 'start')
            wait_for(lambda: any(e['kind'] == 'resume' for e in events()), 'resume after restart')
            time.sleep(2)
            resumed = [e['session'] for e in events() if e['kind'] == 'resume']
            assert resumed == [SIGNALED], events()
            (base / f'exit-{SIGNALED}').touch()
            wait_for(lambda: record(tids['signaled']).get('status') == 'closed', 'resumed exit closed')
            print('PASS: only the signaled conversation was resumed; its deliberate exit then closed it', flush=True)
        finally:
            for sid in (DELIBERATE, SIGNALED):
                (base / f'exit-{sid}').touch()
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
