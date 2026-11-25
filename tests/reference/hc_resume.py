#!/usr/bin/env python3
"""Local Codex and Claude Code recovery for herdr-core. Standard library only."""
import argparse
import contextlib
import fcntl
import json
import os
from pathlib import Path
import re
import signal
import socket
import subprocess
import sys
import tempfile
import time
from hc_resume_harnesses import HARNESSES, get_harness

USER_HOME = Path.home()
STATE = Path(os.environ.get('HC_RESUME_STATE', Path(os.environ.get('XDG_STATE_HOME', USER_HOME / '.local/state')) / 'hc-resume'))
CONFIG = Path(os.environ.get('HC_RESUME_CONFIG', Path(os.environ.get('XDG_CONFIG_HOME', USER_HOME / '.config')) / 'hc-resume/config.json'))
STOPPING = False
STOP_SIGNAL = signal.SIGTERM


def config():
    return json.loads(CONFIG.read_text())


def boot_id():
    return Path('/proc/sys/kernel/random/boot_id').read_text().strip()


def proc(pid):
    try:
        raw = Path(f'/proc/{int(pid)}/stat').read_text().rsplit(')', 1)[1].split()
        return {'pid': int(pid), 'ppid': int(raw[1]), 'start': raw[19], 'state': raw[0]}
    except (OSError, ValueError, TypeError):
        return None


def fingerprint(pid):
    p = proc(pid)
    return f"{p['pid']}:{p['start']}" if p else None


def is_ancestor(ancestor, child):
    for _ in range(64):
        if child == ancestor:
            return True
        p = proc(child)
        if not p or p['ppid'] <= 1 or p['ppid'] == child:
            return False
        child = p['ppid']
    return False


def log(message):
    print(f'hc-resume: {message}', file=sys.stderr, flush=True)


def rpc(method, params=None, socket_path=None):
    path = socket_path or config()['socket']
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(2)
        s.connect(path)
        s.sendall((json.dumps({'jsonrpc': '2.0', 'id': 1, 'method': method,
                              'params': params or {}}) + '\n').encode())
        with s.makefile('rb') as stream:
            reply = json.loads(stream.readline(4 * 1024 * 1024))
    if 'error' in reply:
        raise RuntimeError(str(reply['error']))
    return reply['result']


@contextlib.contextmanager
def locked():
    STATE.mkdir(parents=True, exist_ok=True, mode=0o700)
    with (STATE / 'lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def record_path(terminal):
    if not re.fullmatch(r't[0-9a-z]+', terminal):
        raise ValueError('only local terminal IDs are supported')
    return STATE / (terminal + '.json')


def read_record(terminal):
    try:
        return json.loads(record_path(terminal).read_text())
    except FileNotFoundError:
        return None


def save(record):
    path = record_path(record['terminal'])
    fd, tmp = tempfile.mkstemp(prefix='.record-', dir=STATE)
    try:
        with os.fdopen(fd, 'w') as f:
            json.dump(record, f, ensure_ascii=False, indent=2)
            f.write('\n')
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, path)
        dfd = os.open(STATE, os.O_DIRECTORY)
        try:
            os.fsync(dfd)
        finally:
            os.close(dfd)
    finally:
        if os.path.exists(tmp):
            os.unlink(tmp)


def close_record(r, reason):
    r.update(status='closed', closed_reason=reason, updated=time.time())
    save(r)
    log(f"{r['terminal']}: closed ({reason})")


def core_id():
    return json.loads(Path(config()['core_state'], 'core.json').read_text())['id']


def transcript_for(session, supplied=None, program='codex', allow_pending=False):
    return get_harness(program).transcript(config(), session, supplied, allow_pending)


def is_agent_argv(argv, program):
    return get_harness(program).matches(argv)


def foreground_agent(t, program='codex'):
    fg = t.get('foreground') or {}
    argv = fg.get('argv') or []
    return fg if is_agent_argv(argv, program) else None


def nested_agent_hook(foreground_pid, program):
    child = os.getpid()
    for _ in range(64):
        if child == foreground_pid:
            return False
        p = proc(child)
        if not p or p['ppid'] <= 1:
            return True  # cannot establish ownership
        try:
            argv = [x.decode() for x in Path(f'/proc/{child}/cmdline').read_bytes().split(b'\0') if x]
            # Include print-mode children: they must not replace the parent's ID.
            if get_harness(program).owns_process(argv):
                return True
        except (OSError, UnicodeError):
            pass
        child = p['ppid']
    return True


def hook_agent_in_recovery_shell(t, program='codex'):
    """Our recovery wrapper remains the foreground group leader while Codex runs."""
    fg = t.get('foreground') or {}
    root_pid = t.get('pid')
    if fg.get('pid') != root_pid:
        return None
    old = read_record(t['address'])
    if not old or old.get('status') not in ('active', 'attempting') or old.get('root') != fingerprint(root_pid):
        return None
    child = os.getpid()
    candidate = None
    for _ in range(64):
        if child == root_pid:
            return candidate
        p = proc(child)
        if not p or p['ppid'] <= 1:
            return None
        try:
            argv = [x.decode() for x in Path(f'/proc/{child}/cmdline').read_bytes().split(b'\0') if x]
            if is_agent_argv(argv, program):
                candidate = {'pid': child, 'argv': argv}
        except (OSError, UnicodeError):
            pass
        child = p['ppid']
    return None


def register(terminal, session, transcript=None, cwd=None, require_ancestor=False, program='codex'):
    cfg = config()
    if os.environ.get('HC_TERMINAL_SOCKET', cfg['socket']) != cfg['socket']:
        raise ValueError('different hc core; ignored')
    harness = get_harness(program)
    harness.check_environment(cfg)
    path, meta = transcript_for(session, transcript, program, allow_pending=require_ancestor)
    t = rpc('terminal.get', {'terminal': terminal})
    fg = foreground_agent(t, program)
    if not fg and require_ancestor:
        fg = hook_agent_in_recovery_shell(t, program)
    if not fg or t.get('state') != 'live' or not t.get('keep'):
        raise ValueError(f'requires a live kept terminal with foreground {program}')
    if require_ancestor and not is_ancestor(fg['pid'], os.getpid()):
        raise ValueError('hook is not a child of this terminal’s foreground agent')
    if require_ancestor and harness.reject_nested and nested_agent_hook(fg['pid'], program):
        raise ValueError('nested agent session; ignored')
    root = fingerprint(t.get('pid'))
    agent = fingerprint(fg['pid'])
    if not root or not agent:
        raise ValueError('process vanished while recording')
    workdir_value = cwd or meta.get('cwd')
    if not workdir_value:
        raise ValueError('missing working directory')
    workdir = str(Path(workdir_value).resolve())
    if not Path(workdir).is_dir():
        raise ValueError('working directory is missing')
    with locked():
        old = read_record(terminal) or {}
        # A failed resume must not re-arm itself merely by running its start hook.
        in_attempt = (old.get('status') == 'attempting' and
                      old.get('session') == session and old.get('program', 'codex') == program and
                      old.get('attempt_boot') == boot_id())
        r = {'version': 2, 'program': program, 'core_id': core_id(), 'terminal': terminal,
             'created_ms': t['created_ms'], 'session': session,
             'transcript': str(path), 'cwd': workdir,
             'boot': boot_id(), 'root': root, 'agent': agent,
             'status': 'attempting' if in_attempt else 'active', 'updated': time.time()}
        if in_attempt:
            r.update({k: old[k] for k in ('attempt_boot', 'attempt_root', 'attempt_at')})
        save(r)
    log(f'{terminal}: recorded {program} {session}')


def hook(program='codex'):
    payload = json.load(sys.stdin)
    terminal = os.environ.get('HC_TERMINAL_ID')
    if not terminal or payload.get('hook_event_name') != 'SessionStart':
        return
    session = payload.get('session_id', '')
    if not get_harness(program).accept_hook(payload, os.environ):
        return
    # The first foreground poll can lag program startup by ~500 ms.
    for attempt in range(4):
        try:
            register(terminal, session, payload.get('transcript_path'),
                     payload.get('cwd'), require_ancestor=True, program=program)
            return
        except (OSError, RuntimeError, ValueError) as e:
            if attempt == 3:
                log(f'hook skipped: {e}')
            else:
                time.sleep(0.3)


def recovery_eligible(r, t, current_boot, current_root, identity):
    if not r or r.get('status') != 'active':
        return False
    if r.get('core_id') != identity or r.get('created_ms') != t.get('created_ms'):
        return False
    if not t.get('keep') or t.get('state') != 'live':
        return False
    return r['boot'] != current_boot or r['root'] != current_root


def shutting_down():
    # SIGTERM is the important guard. This also covers a monitor racing shutdown.
    if STOPPING:
        return True
    try:
        p = subprocess.run(['systemctl', 'is-system-running'], capture_output=True,
                           text=True, timeout=1)
        return p.stdout.strip() == 'stopping'
    except (OSError, subprocess.TimeoutExpired):
        return True  # cannot establish normal operation: preserve records


def reconcile():
    terms = {t['address']: t for t in rpc('terminal.list', {'all': True})['terminals']
             if '/' not in t['address']}
    if shutting_down():
        return
    now = time.time()
    current_boot = boot_id()
    with locked():
        for path in STATE.glob('t*.json'):
            r = json.loads(path.read_text())
            if r.get('status') not in ('active', 'attempting'):
                continue
            t = terms.get(r['terminal'])
            if t is None or t.get('created_ms') != r.get('created_ms'):
                close_record(r, 'terminal removed or replaced')
                continue
            if not t.get('keep') or (t.get('state') == 'finished' and
                                      t.get('reason') in ('exited', 'killed')):
                close_record(r, 'terminal closed or keep disabled')
                continue
            # Do NOT erase the last good record during a reboot/core recovery.
            if r['boot'] != current_boot or fingerprint(t.get('pid')) != r['root']:
                continue
            agent_pid = int(r['agent'].split(':')[0])
            alive = fingerprint(agent_pid) == r['agent']
            if alive:
                if r.get('missing_since'):
                    r.pop('missing_since', None)
                    save(r)
                if r['status'] == 'attempting' and now - r['attempt_at'] >= 30:
                    r['status'] = 'active'
                    save(r)
                continue
            fg = t.get('foreground') or {}
            # Only clear after a stable, ordinary shell return, never on a null
            # foreground sample while a holder/core is disappearing.
            if fg.get('pid') != t.get('pid') or Path((fg.get('argv') or [''])[0]).name not in ('bash', 'zsh', 'fish', 'sh'):
                continue
            if not r.get('missing_since'):
                r['missing_since'] = now
                save(r)
            elif now - r['missing_since'] >= 10:
                close_record(r, 'agent exited; shell remained alive')


def resume_command(record, cfg):
    return get_harness(record.get('program', 'codex')).resume_argv(cfg, record['session'])


def stop_signal(signum, frame):
    global STOPPING, STOP_SIGNAL
    STOPPING = True
    STOP_SIGNAL = signum


def exit_by_signal():
    # hc must see loss by signal, not a successful program exit.
    signal.signal(STOP_SIGNAL, signal.SIG_DFL)
    os.kill(os.getpid(), STOP_SIGNAL)


def daemon():
    signal.signal(signal.SIGTERM, stop_signal)
    signal.signal(signal.SIGINT, stop_signal)
    log('monitor started (5 second interval)')
    last_error = None
    while not STOPPING:
        try:
            reconcile()
            last_error = None
        except (OSError, ValueError, RuntimeError, KeyError) as e:
            if str(e) != last_error:
                log(f'monitor waiting: {e}')
                last_error = str(e)
        for _ in range(10):
            if STOPPING:
                break
            time.sleep(0.5)


def recovery_shell():
    try:
        cfg = config()
    except (OSError, ValueError) as exc:
        log(f'config unavailable; opening default shell: {exc}')
        shell = os.environ.get('SHELL', '/bin/sh')
        os.execv(shell, [shell])
    terminal = os.environ.get('HC_TERMINAL_ID', '')
    signal.signal(signal.SIGTERM, stop_signal)
    signal.signal(signal.SIGHUP, stop_signal)
    # The child receives terminal Ctrl+C too. Do not kill the wrapper while
    # Codex handles it. Caught (not ignored) handlers reset to default on exec.
    signal.signal(signal.SIGINT, lambda *_: None)
    signal.signal(signal.SIGQUIT, lambda *_: None)
    selected = None
    try:
        if terminal and os.environ.get('HC_TERMINAL_SOCKET') == cfg['socket']:
            # Core may still be publishing this new PID when the shell starts.
            for _ in range(30):
                try:
                    t = rpc('terminal.get', {'terminal': terminal})
                    if t.get('pid') == os.getpid():
                        break
                except (OSError, ValueError, RuntimeError):
                    pass
                time.sleep(0.1)
            else:
                raise ValueError('core has not published this recovery shell')
            with locked():
                r = read_record(terminal)
                root = fingerprint(os.getpid())
                if recovery_eligible(r, t, boot_id(), root, core_id()):
                    if r['boot'] == boot_id() and fingerprint(int(r['agent'].split(':')[0])) == r['agent']:
                        raise ValueError('original agent process is still alive')
                    transcript_for(r['session'], r['transcript'], r.get('program', 'codex'))
                    r.update(status='attempting', attempt_boot=boot_id(),
                             attempt_root=root, attempt_at=time.time(),
                             boot=boot_id(), root=root)
                    save(r)  # claim durably BEFORE launching; at most one attempt
                    selected = r
        if selected and not STOPPING:
            os.chdir(selected['cwd'])
            log(f"{terminal}: resuming {selected.get('program', 'codex')} {selected['session']}")
            env = os.environ.copy()
            env.pop('CODEX_THREAD_ID', None)
            harness = get_harness(selected.get('program', 'codex'))
            env[harness.home_env] = cfg[harness.home_key]
            started = time.time()
            child = subprocess.Popen(resume_command(selected, cfg), env=env)
            # Store the child directly as well: recovery works if a hook needs review.
            with locked():
                r = read_record(terminal)
                r['agent'] = fingerprint(child.pid) or '0:0'
                save(r)
            while child.poll() is None:
                time.sleep(0.5)
                if STOPPING:
                    # Keep the record on host shutdown; do not turn a signal into
                    # a normal-close marker. The holder also signals its group.
                    child.terminate()
                    exit_by_signal()
                if time.time() - started >= 30:
                    with locked():
                        r = read_record(terminal)
                        if r['status'] == 'attempting':
                            r['status'] = 'active'
                            save(r)
            if not shutting_down():
                with locked():
                    r = read_record(terminal)
                    close_record(r, f'resumed agent ended ({child.returncode})')
    except (OSError, ValueError, RuntimeError, KeyError) as e:
        log(f'recovery skipped: {e}')
    if STOPPING:
        exit_by_signal()
    else:
        signal.signal(signal.SIGTERM, signal.SIG_DFL)
        signal.signal(signal.SIGHUP, signal.SIG_DFL)
        shell = cfg['shell']
        os.execv(shell[0], shell)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    for name in ('daemon', 'shell', 'status', 'check', 'harnesses'):
        sub.add_parser(name)
    p = sub.add_parser('hook')
    p.add_argument('--agent', choices=sorted(HARNESSES), default='codex')
    p = sub.add_parser('record', help='explicitly associate a running agent session')
    p.add_argument('--agent', choices=sorted(HARNESSES), default='codex')
    p.add_argument('terminal')
    p.add_argument('session')
    p = sub.add_parser('forget', help='disable automatic recovery for a terminal')
    p.add_argument('terminal')
    args = parser.parse_args()
    if args.command == 'harnesses':
        for name, harness in sorted(HARNESSES.items()):
            print(f'{name}\t{harness.description}')
    elif args.command == 'hook':
        hook(args.agent)
    elif args.command == 'daemon':
        daemon()
    elif args.command == 'shell':
        recovery_shell()
    elif args.command == 'record':
        register(args.terminal, args.session, program=args.agent)
    elif args.command == 'check':
        reconcile()
    elif args.command == 'status':
        with locked():
            for path in sorted(STATE.glob('t*.json')):
                r = json.loads(path.read_text())
                print(f"{r['terminal']}\t{r['status']}\t{r.get('program', 'codex')}\t{r['session']}\t{r['cwd']}")
    elif args.command == 'forget':
        with locked():
            r = read_record(args.terminal)
            if r:
                close_record(r, 'user disabled recovery')


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError) as e:
        log(str(e))
        sys.exit(0 if 'hook' in sys.argv else 1)
