"""Four review regressions using private RPC, real ancestry/signals, and fake agents."""
import json
import os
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
        self.script('systemctl', 'if [ -f "$FIX/gate" ]; then touch "$FIX/called"; while [ ! -f "$FIX/release" ]; do /bin/sleep .01; done; fi\necho running\n')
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

    def test_monitor_snapshot_cannot_close_later_registration(self):
        b = self.base
        (b/'root').write_text(str(os.getpid()))
        (b/'gate').touch()
        check, _ = self.spawn('check')
        wait(lambda: (b/'called').exists())
        register, _ = self.spawn('record', 't1', SID)
        wait(lambda: (b/'get-called').exists())
        # Registration has fetched the terminal; it must wait for this pass's lock.
        time.sleep(.05)
        self.assertIsNone(register.poll())
        (b/'release').touch()
        self.assertEqual(check.wait(5), 0)
        self.assertEqual(register.wait(5), 0)
        self.assertEqual(json.loads(self.record.read_text())['status'], 'active')

    def test_sigterm_during_probe_preserves_record(self):
        self.seed()
        (self.base/'gate').touch()
        p, _ = self.spawn('daemon')
        wait(lambda: (self.base/'called').exists())
        p.send_signal(signal.SIGTERM)
        (self.base/'release').touch()
        self.assertEqual(p.wait(5), 0)
        self.assertEqual(json.loads(self.record.read_text())['status'], 'active')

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

if __name__ == '__main__':
    unittest.main()
