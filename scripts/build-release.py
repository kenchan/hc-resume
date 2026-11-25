#!/usr/bin/env python3
"""Build release binaries without embedding the builder's personal directories."""
import argparse
import os
from pathlib import Path
import shlex
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--cargo', default='cargo')
args = parser.parse_args()
root = Path(__file__).resolve().parents[1]
env = os.environ.copy()
flags = env.get('CARGO_ENCODED_RUSTFLAGS')
flags = flags.split('\x1f') if flags else shlex.split(env.get('RUSTFLAGS', ''))
mappings = [(Path.home(), '/build/user'),
            (Path(env.get('CARGO_HOME', Path.home()/'.cargo')), '/build/cargo'),
            (root, '/build/hc-resume')]
for path, replacement in mappings:
    flags.append(f'--remap-path-prefix={path.resolve()}={replacement}')
env['CARGO_ENCODED_RUSTFLAGS'] = '\x1f'.join(flags)
subprocess.run([args.cargo, 'build', '--release', '--locked'], cwd=root, env=env, check=True)
