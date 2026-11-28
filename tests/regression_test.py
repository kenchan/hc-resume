"""Review regressions using private RPC, real ancestry/signals, real shells and fake agents."""
import json
import os
import pty
import shutil
from pathlib import Path
import signal
import socket
import struct
import subprocess as sp
import tempfile
import threading
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
BIN = os.environ.get('HC_RESUME_BIN', str(ROOT / 'target/debug/hc-resume'))
SID = '11111111-1111-4111-8111-111111111111'
SID2 = '22222222-2222-4222-8222-222222222222'

def wait(fn, timeout=8):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if fn():
            return
        time.sleep(.01)
    raise AssertionError('test condition timed out')

class Regressions(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix='hc-regression-')
        self.addCleanup(self.tmp.cleanup)
        self.base = b = Path(self.tmp.name)
        self.children = []
        self.addCleanup(self.cleanup_processes)
        self.store = b / 'records'
        self.store.mkdir()
        self.record = self.store / 't1.json'
        self.transcript = b / 'cx/sessions' / f'{SID}.jsonl'
        self.transcript.parent.mkdir(parents=True)
        self.transcript.write_text(json.dumps(dict(type='session_meta', payload=dict(id=SID, source='cli', cwd=str(b)))))
        self.claude_transcript = b / 'cl/projects/test' / f'{SID2}.jsonl'
        self.claude_transcript.parent.mkdir(parents=True)
        self.claude_transcript.write_text(json.dumps(dict(sessionId=SID2, cwd=str(b))))
        (b / 'core.json').write_text('{"id":"core"}')
        self.script('shell', 'touch "$FIX/shell-reached"\n')
        cfg = dict(socket=str(b/'sock'), core_state=str(b), codex_home=str(b/'cx'), claude_home=str(b/'cl'), codex=str(b/'codex'), shell=[str(b/'shell')])
        (b/'config.json').write_text(json.dumps(cfg))
        self.env = {k:v for k,v in os.environ.items() if not k.startswith(('HC_', 'CODEX_', 'CLAUDE_'))}
        self.env.update(PATH=str(b)+':/usr/bin:/bin', FIX=str(b), RESUME_BIN=BIN, HC_TERMINAL_ID='t1', HC_TERMINAL_SOCKET=str(b/'sock'), HC_RESUME_CONFIG=str(b/'config.json'), HC_RESUME_STATE=str(self.store))
        self.listener = socket.socket(socket.AF_UNIX)
        self.listener.bind(str(b/'sock'))
        self.listener.listen()
        self.listener.settimeout(.1)
        self.done = threading.Event()
        self.server = threading.Thread(target=self.serve)
        self.server.start()
        self.addCleanup(self.close_server)

    def script(self, name, text):
        p = self.base / name
        p.write_text('#!/bin/sh\n' + text)
        p.chmod(0o700)

    def close_server(self):
        self.done.set()
        self.server.join(2)
        self.listener.close()

    def serve(self):
        b = self.base
        while not self.done.is_set():
            try:
                conn, _ = self.listener.accept()
            except socket.timeout:
                continue
            with conn:
                with conn.makefile() as stream:
                    req = json.loads(stream.readline())
                peer = struct.unpack('3i', conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]
                if not (b/'root').exists():
                    (b/'root').write_text(str(peer))
                pid = int((b/'root').read_text())
                term = dict(pid=pid, foreground=dict(pid=pid, argv=['hc-resume','shell'] if (b/'wrapper').exists() else ['codex']), address='t1', keep=True, state='live', created_ms=123)
                if req['method'] == 'terminal.list':
                    result = {'terminals': []}
                else:
                    (b/'get-called').touch()
                    result = term
                try:
                    conn.sendall((json.dumps(dict(result=result))+'\n').encode())
                except BrokenPipeError:
                    pass

    def spawn(self, *args, payload=None):
        log = self.base / f'log-{len(self.children)}'
        with log.open('w') as out:
            p = sp.Popen([BIN, *args], env=self.env, stdin=sp.PIPE if payload else sp.DEVNULL, stdout=sp.DEVNULL, stderr=out, text=True, start_new_session=True)
        self.children.append(p)
        if payload:
            p.stdin.write(json.dumps(payload))
            p.stdin.close()
        return p, log

    def cleanup_processes(self):
        for p in self.children:
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            p.wait()

    def seed(self):
        self.record.write_text(json.dumps(dict(terminal='t1', core_id='core', created_ms=123, session=SID, program='codex', status='active', agent='99999999:0', boot='old', root='9:1', cwd=str(self.base), transcript=str(self.transcript))))

    def test_cross_harness_child_cannot_replace_recovered_parent(self):
        b = self.base
        self.seed()
        (b/'wrapper').touch()
        source = b/'agent.c'
        source.write_text(r'''
#include <libgen.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <sys/wait.h>
int main(int argc, char **argv) {
  int outer = strcmp(basename(argv[0]), "codex") == 0;
  pid_t p = fork();
  if (p == 0) {
    if (outer) execl("./claude", "claude", (char*)0);
    else execl(getenv("RESUME_BIN"), "hc-resume", "hook", "--agent", "claude", (char*)0);
    return 1;
  }
  waitpid(p, 0, 0);
  if (outer) {
    FILE *f = fopen("waiting", "w"); fclose(f);
    while (access("quit", F_OK) != 0) usleep(10000);
  }
}
''')
        sp.run(['cc', str(source), '-o', str(b/'codex')], check=True)
        (b/'claude').symlink_to(b/'codex')
        p, log = self.spawn('shell', payload=dict(hook_event_name='SessionStart', session_id=SID2, transcript_path=str(self.claude_transcript), cwd=str(b)))
        wait(lambda: (b/'waiting').exists())
        saved = json.loads(self.record.read_text())
        self.assertEqual((saved['program'], saved['session']), ('codex', SID))
        self.assertIn('hook skipped', log.read_text())
        (b/'quit').touch()
        p.wait(5)

    def test_registration_after_failed_attempt_becomes_active(self):
        b = self.base
        (b/'root').write_text(str(os.getpid()))
        with open('/proc/sys/kernel/random/boot_id') as f:
            boot = f.read().strip()
        for age, expected in ((60, 'active'), (0, 'attempting')):
            with self.subTest(age=age):
                self.record.write_text(json.dumps(dict(terminal='t1', core_id='core', created_ms=123, session=SID, program='codex', status='attempting', attempt_boot=boot, attempt_at=time.time() - age, agent='99999999:0', boot=boot, root='9:1', cwd=str(b), transcript=str(self.transcript))))
                register, _ = self.spawn('record', 't1', SID)
                self.assertEqual(register.wait(5), 0)
                self.assertEqual(json.loads(self.record.read_text())['status'], expected)

    def test_bookkeeping_failure_does_not_abandon_child(self):
        b = self.base
        self.seed()
        (b/'wrapper').touch()
        self.script('codex', 'echo $$ > "$FIX/launched"\nwhile [ ! -f "$FIX/quit" ]; do /bin/sleep .1; done\n')
        p, log = self.spawn('shell')
        wait(lambda: (b/'launched').exists())
        child = int((b/'launched').read_text())
        wait(lambda: json.loads(self.record.read_text())['agent'].startswith(f'{child}:'))
        saved = self.record.read_text()
        self.record.write_text('{"incomplete":')
        wait(lambda: 'continuing supervision' in log.read_text(), timeout=8)
        self.assertIsNone(p.poll())
        self.assertFalse((b/'shell-reached').exists())
        os.kill(child, 0)
        self.record.write_text(saved)
        (b/'quit').touch()
        self.assertEqual(p.wait(5), 0)
        self.assertEqual(json.loads(self.record.read_text())['status'], 'closed')

AGENT = r'''
import json, os, sys
def fp(pid):
    with open(f'/proc/{pid}/stat') as f:
        return f"{pid}:{f.read().rsplit(')', 1)[1].split()[19]}"
with open('/proc/sys/kernel/random/boot_id') as f:
    boot = f.read().strip()
record = dict(terminal='t1', status='active', session=sys.argv[2], boot=boot,
              root=fp(os.getppid()), agent=fp(os.getpid()))
with open(sys.argv[1], 'w') as f:
    json.dump(record, f)
sys.exit(int(sys.argv[3]))
'''

class PromptHook(unittest.TestCase):
    """The init snippet in real interactive shells: settle only a deliberate exit."""
    SHELLS = {'bash': ['bash', '--norc', '--noprofile', '-i'],
              'zsh': ['zsh', '-f', '-i'],
              'fish': ['fish', '--no-config', '-i']}

    def run_shell(self, name, base, lines, before=(), after=()):
        argv = self.SHELLS[name]
        env = {k: v for k, v in os.environ.items() if not k.startswith(('HC_', 'CODEX_', 'CLAUDE_'))}
        env.update(HC_TERMINAL_ID='t1', HC_RESUME_STATE=str(base / 'records'),
                   HC_RESUME_LAUNCHER=BIN, HOME=str(base), TERM='dumb',
                   PATH=str(base / 'bin') + ':' + os.environ.get('PATH', '/usr/bin:/bin'))
        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(base)
            os.execvpe(argv[0], argv, env)
        def drain():
            try:
                while os.read(fd, 65536):
                    pass
            except OSError:
                pass
        reader = threading.Thread(target=drain, daemon=True)
        reader.start()
        init = f'{BIN} init fish | source' if name == 'fish' else f'eval "$({BIN} init {name})"'
        try:
            for line in [*before, init, *after, *lines, 'touch done']:
                os.write(fd, (line + '\n').encode())
                time.sleep(.3)
            wait(lambda: (base / 'done').exists())
            time.sleep(.3)
        finally:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
            os.close(fd)

    def test_only_status_zero_closes_and_later_success_keeps_signal_exit(self):
        found = [n for n in self.SHELLS if shutil.which(n)]
        if not found:
            self.skipTest('no supported shell installed')
        for name in found:
            with self.subTest(name), tempfile.TemporaryDirectory(prefix='hc-prompt-') as tmp:
                base = Path(tmp)
                (base / 'records').mkdir()
                (base / 'agent.py').write_text(AGENT)
                record = base / 'records/t1.json'
                agent = f'python3 agent.py {record} {SID}'
                self.run_shell(name, base, [f'{agent} 143', 'true'])
                saved = json.loads(record.read_text())
                self.assertEqual((saved['status'], saved.get('agent_exit')), ('active', 143))
                (base / 'done').unlink()
                self.run_shell(name, base, [f'{agent} 0'])
                self.assertEqual(json.loads(record.read_text())['status'], 'closed')

    def test_other_prompt_hooks_cannot_turn_a_signal_into_success(self):
        found = [n for n in self.SHELLS if shutil.which(n)]
        if not found:
            self.skipTest('no supported shell installed')
        others = {'bash': (['PROMPT_COMMAND="true"'], ['PROMPT_COMMAND="true;$PROMPT_COMMAND"']),
                  'zsh': (['precmd() { true }'], ['other_precmd() { true }', 'precmd_functions=(other_precmd $precmd_functions)']),
                  'fish': (['function other_before --on-event fish_postexec; true; end'],
                           ['function other_after --on-event fish_postexec; true; end'])}
        for name in found:
            with self.subTest(name), tempfile.TemporaryDirectory(prefix='hc-order-') as tmp:
                base = Path(tmp)
                (base / 'records').mkdir()
                (base / 'agent.py').write_text(AGENT)
                record = base / 'records/t1.json'
                before, after = others[name]
                self.run_shell(name, base, [f'python3 agent.py {record} {SID} 143'], before=before, after=after)
                saved = json.loads(record.read_text())
                self.assertEqual((saved['status'], saved.get('agent_exit')), ('active', 143))

    def test_codex_gets_no_daemon_unless_user_defined_codex(self):
        found = [n for n in self.SHELLS if shutil.which(n)]
        if not found:
            self.skipTest('no supported shell installed')
        user_alias = {'bash': "alias codex='echo user >> calls'",
                      'zsh': "alias codex='echo user >> calls'",
                      'fish': "function codex; echo user >> calls; end"}
        for name in found:
            with self.subTest(name), tempfile.TemporaryDirectory(prefix='hc-codex-') as tmp:
                base = Path(tmp)
                (base / 'records').mkdir()
                (base / 'bin').mkdir()
                fake = base / 'bin/codex'
                fake.write_text('#!/bin/sh\necho "$*" >> calls\n')
                fake.chmod(0o700)
                self.run_shell(name, base, ['codex resume x', 'codex --remote ws://h', 'codex --no-daemon'])
                self.assertEqual((base / 'calls').read_text().splitlines(),
                                 ['--no-daemon resume x', '--remote ws://h', '--no-daemon'])
                (base / 'calls').unlink()
                (base / 'done').unlink()
                self.run_shell(name, base, ['codex resume x'], before=[user_alias[name]])
                self.assertTrue((base / 'calls').read_text().startswith('user'), name)

if __name__ == '__main__':
    unittest.main()
