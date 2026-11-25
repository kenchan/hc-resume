"""Generate/review installation changes; preserve unrelated settings and hooks."""
import argparse
import datetime
import json
import os
from pathlib import Path
import pwd
import shlex
import shutil
import subprocess
import sys
import tempfile
import tomllib

from hc_resume_harnesses import HARNESSES, get_harness

BEGIN = '# BEGIN hc-resume managed shell\n'
END = '# END hc-resume managed shell\n'


def read_json(path, default):
    return json.loads(path.read_text()) if path.exists() else default


def systemd_quote(value):
    if '\n' in value or '\r' in value:
        raise ValueError('newlines are not allowed in installation paths')
    return '"' + value.replace('\\', '\\\\').replace('"', '\\"').replace('%', '%%') + '"'


def plan_install(user_home, source, agents, binaries, config_root=None, state_root=None, runtime=None):
    """Pure planning phase. Tests use a temporary home; no systemd calls here."""
    user_home, source = Path(user_home), Path(source).resolve()
    config_root = Path(config_root or user_home / '.config')
    state_root = Path(state_root or user_home / '.local/state')
    runtime = Path(runtime or f'/run/user/{os.getuid()}')
    config_path = config_root / 'hc-resume/config.json'
    state_path = state_root / 'hc-resume'
    cfg = read_json(config_path, {})
    defaults = {'socket': str(runtime / 'herdr-core/default.sock'),
                'core_state': str(state_root / 'herdr-core/default'),
                'shell': [os.environ.get('SHELL') or pwd.getpwuid(os.getuid()).pw_shell or '/bin/sh']}
    for k, v in defaults.items():
        cfg.setdefault(k, v)
    script = source / 'hc_resume.py'
    if not script.is_file():
        raise ValueError('hc_resume.py must remain alongside the installer')
    # The launcher pins config/state so hook and recovery invocations agree even
    # when a systemd service has a different XDG environment from the login shell.
    launcher = user_home / '.local/bin/hc-resume'
    exports = f'export HC_RESUME_CONFIG={shlex.quote(str(config_path))}\nexport HC_RESUME_STATE={shlex.quote(str(state_path))}\n'
    launch_text = '#!/bin/sh\n' + exports + 'exec ' + shlex.join([sys.executable, str(script)]) + ' "$@"\n'
    changes = {launcher: (launch_text, 0o755)}
    command = shlex.join([str(launcher), 'hook'])
    hook_entries = []
    for name in agents:
        harness = get_harness(name)
        if binaries.get(name):
            cfg[name] = binaries[name]
        else:
            cfg.setdefault(name, shutil.which(name) or str(user_home / '.local/bin' / name))
        cfg.setdefault(harness.home_key, os.environ.get(harness.home_env) or str(user_home / harness.home_default))
        path = harness.hook_file(cfg)
        document = read_json(path, {})
        hook_command = command + ' --agent ' + name
        groups = document.setdefault('hooks', {}).setdefault('SessionStart', [])
        if not any(h.get('command') == hook_command for group in groups for h in group.get('hooks', [])):
            groups.append({'hooks': [{'type': 'command', 'command': hook_command, 'timeout': 5}]})
        changes[path] = (json.dumps(document, indent=2) + '\n', 0o600)
        hook_entries.append({'path': str(path), 'command': hook_command})
    changes[config_path] = (json.dumps(cfg, indent=2) + '\n', 0o600)

    core_config = config_root / 'herdr-core/config.toml'
    core_text = core_config.read_text() if core_config.exists() else ''
    core = tomllib.loads(core_text)
    shell_argv = [str(launcher), 'shell']
    if BEGIN not in core_text and 'shell' in core:
        raise ValueError('herdr-core already has a custom shell; see docs/installation.md before changing it')
    shell_block = BEGIN + 'shell = ' + json.dumps(shell_argv) + '\n' + END
    if BEGIN in core_text:
        start, remainder = core_text.split(BEGIN, 1)
        _, tail = remainder.split(END, 1)
        core_text = start + shell_block + tail
    else:
        core_text = shell_block + core_text
    changes[core_config] = (core_text, 0o600)

    hc = binaries.get('hc') or shutil.which('hc')
    if not hc:
        raise ValueError('hc is not installed or on PATH; supply --hc /absolute/path')
    units = config_root / 'systemd/user'
    path_env = ':'.join([str(user_home / '.local/bin'), str(Path(hc).parent),
                         *(str(Path(cfg[name]).parent) for name in agents), '/usr/local/bin', '/usr/bin', '/bin'])
    environment = '\n'.join('Environment=' + systemd_quote(f'{k}={v}') for k, v in {
        'PATH': path_env, 'XDG_CONFIG_HOME': str(config_root), 'XDG_STATE_HOME': str(state_root),
        'HC_SOCKET': cfg['socket']}.items())
    changes[units / 'hc-resume-core.service'] = (f'''[Unit]
Description=Start herdr-core for kept terminal recovery
After=network.target

[Service]
Type=oneshot
RemainAfterExit=yes
{environment}
ExecStart={systemd_quote(hc)} server start
KillMode=process
TimeoutStartSec=30

[Install]
WantedBy=default.target
''', 0o644)
    changes[units / 'hc-resume.service'] = (f'''[Unit]
Description=Monitor agent recovery records for herdr-core
Wants=hc-resume-core.service
After=hc-resume-core.service

[Service]
Type=simple
{environment}
ExecStart={systemd_quote(str(launcher))} daemon
Restart=on-failure
RestartSec=5
TimeoutStopSec=5
UMask=0077
NoNewPrivileges=true

[Install]
WantedBy=default.target
''', 0o644)
    manifest_path = state_path / 'install.json'
    previous = read_json(manifest_path, {})
    # Reinstalling with one harness must not forget another installed hook.
    hooks = {entry['command']: entry for entry in previous.get('hooks', [])}
    hooks.update({entry['command']: entry for entry in hook_entries})
    manifest = {'version': 1, 'core_config': str(core_config), 'shell_block': shell_block,
                'hooks': list(hooks.values()), 'launcher': str(launcher),
                'units': [str(units / name) for name in ('hc-resume.service', 'hc-resume-core.service')]}
    changes[manifest_path] = (json.dumps(manifest, indent=2) + '\n', 0o600)
    return changes, state_path


def apply_plan(changes, state_path, dry_run=False):
    changed = {p: (text, mode) for p, (text, mode) in changes.items()
               if not p.exists() or p.read_text() != text}
    for path in changed:
        print(('would write ' if dry_run else 'write ') + str(path))
    if dry_run or not changed:
        return
    state_path.mkdir(parents=True, exist_ok=True, mode=0o700)
    state_path.chmod(0o700)
    backup = state_path / 'install-backups' / datetime.datetime.now().strftime('%Y%m%d-%H%M%S-%f')
    backup.mkdir(parents=True, mode=0o700)
    backup.chmod(0o700)
    for i, (path, (text, mode)) in enumerate(changed.items()):
        if path.exists():
            dest = backup / f'{i}-{path.name}'
            shutil.copy2(path, dest)
            dest.chmod(0o600)
        path.parent.mkdir(parents=True, exist_ok=True)
        fd, tmp = tempfile.mkstemp(prefix='.hc-resume-', dir=path.parent)
        try:
            with os.fdopen(fd, 'w') as stream:
                stream.write(text)
                stream.flush()
                os.fsync(stream.fileno())
            os.chmod(tmp, mode)
            os.replace(tmp, path)
        finally:
            if os.path.exists(tmp):
                os.unlink(tmp)
    print('backups: ' + str(backup))


def plan_uninstall(manifest_path):
    manifest = read_json(manifest_path, {})
    if not manifest:
        raise ValueError('installation manifest not found')
    changes = {}
    core = Path(manifest['core_config'])
    if core.exists():
        text = core.read_text()
        if manifest['shell_block'] not in text:
            raise ValueError('managed core shell changed; remove it manually before uninstalling')
        changes[core] = (text.replace(manifest['shell_block'], '', 1), 0o600)
    for entry in manifest['hooks']:
        path = Path(entry['path'])
        if not path.exists():
            continue
        doc = json.loads(changes[path][0]) if path in changes else read_json(path, {})
        groups = doc.get('hooks', {}).get('SessionStart', [])
        kept = []
        for group in groups:
            handlers = [h for h in group.get('hooks', []) if h.get('command') != entry['command']]
            if handlers:
                kept.append(dict(group, hooks=handlers))
        if 'SessionStart' in doc.get('hooks', {}):
            doc['hooks']['SessionStart'] = kept
        changes[path] = (json.dumps(doc, indent=2) + '\n', 0o600)
    return changes, [Path(manifest['launcher']), *(Path(p) for p in manifest['units']), manifest_path]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--agents', nargs='+', choices=sorted(HARNESSES), default=sorted(HARNESSES))
    parser.add_argument('--hc', help='path to hc executable')
    for name in HARNESSES:
        parser.add_argument('--' + name, help=f'path to {name} executable')
    parser.add_argument('--dry-run', action='store_true', help='show affected paths without changing files')
    parser.add_argument('--enable', action='store_true', help='enable/start user services after installation')
    parser.add_argument('--uninstall', action='store_true', help='remove managed settings and services; keep records')
    args = parser.parse_args()
    if os.geteuid() == 0:
        parser.error('run as your normal user, not with sudo')
    config_root = Path(os.environ.get('XDG_CONFIG_HOME', Path.home() / '.config'))
    state_root = Path(os.environ.get('XDG_STATE_HOME', Path.home() / '.local/state'))
    state_path = state_root / 'hc-resume'
    try:
        if args.uninstall:
            changes, remove = plan_uninstall(state_path / 'install.json')
            if not args.dry_run:
                subprocess.run(['systemctl', '--user', 'disable', '--now', 'hc-resume.service', 'hc-resume-core.service'], check=True)
            apply_plan(changes, state_path, args.dry_run)
            for path in remove:
                print(('would remove ' if args.dry_run else 'remove ') + str(path))
                if not args.dry_run:
                    path.unlink(missing_ok=True)
            if not args.dry_run:
                subprocess.run(['systemctl', '--user', 'daemon-reload'], check=True)
            return
        binaries = {name: getattr(args, name) for name in ['hc', *HARNESSES]}
        changes, state_path = plan_install(Path.home(), Path(__file__).parent, args.agents, binaries,
                                          config_root, state_root, os.environ.get('XDG_RUNTIME_DIR'))
        apply_plan(changes, state_path, args.dry_run)
        if args.enable and not args.dry_run:
            subprocess.run(['systemctl', '--user', 'daemon-reload'], check=True)
            subprocess.run(['systemctl', '--user', 'enable', '--now', 'hc-resume-core.service', 'hc-resume.service'], check=True)
        if not args.dry_run:
            print('Review the new SessionStart hooks in your agent. Hook trust and linger were not changed.')
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as exc:
        parser.exit(1, f'hc-resume-install: {exc}\n')


if __name__ == '__main__':
    main()
