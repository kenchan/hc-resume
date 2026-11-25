#!/usr/bin/env python3
"""Collect unmodified upstream license/notice texts for the locked Linux build."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
# Every current expression permits MIT; unicode-ident additionally requires Unicode-3.0.
REVIEWED = {'MIT', 'MIT OR Apache-2.0', 'Apache-2.0 OR MIT', 'Unlicense OR MIT',
            'Unlicense/MIT', '(MIT OR Apache-2.0) AND Unicode-3.0',
            'Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT'}

def collect(target, out, cargo='cargo', rustc='rustc'):
    metadata = json.loads(subprocess.check_output([cargo, 'metadata', '--locked', '--offline',
        '--format-version', '1', '--filter-platform', target], cwd=ROOT, text=True))
    active = {n['id'] for n in metadata['resolve']['nodes']}
    packages = sorted((p for p in metadata['packages'] if p['id'] in active and p['name'] != 'hc-resume'),
                      key=lambda p:(p['name'], p['version']))
    parts = ['Third-party notices for hc-resume\n\n'
             'These upstream components are separate from the project MIT license.\n'
             'For the listed alternatives this distribution uses the MIT option,\n'
             'plus Unicode-3.0 where required. All supplied license alternatives\n'
             'are preserved below for reference. Build-time crates are included too.\n']
    for package in packages:
        expression = package.get('license')
        if expression not in REVIEWED:
            raise RuntimeError(f"Review new license expression: {package['name']}: {expression}")
        directory = Path(package['manifest_path']).parent
        files = sorted(p for p in directory.rglob('*') if p.is_file()
                       and p.name.lower().startswith(('license', 'licence', 'copying', 'notice')))
        if not files:
            raise RuntimeError(f"Missing license text: {package['name']}")
        if 'Unicode-3.0' in expression and not any('unicode' in p.name.lower() for p in files):
            raise RuntimeError('Missing required Unicode license text')
        parts.append(f"\n{'='*72}\n{package['name']} {package['version']}\nDeclared license: {expression}\n")
        for path in files:
            parts.append(f'\n--- {path.relative_to(directory)} ---\n{path.read_text()}\n')
    sysroot = Path(subprocess.check_output([rustc, '--print', 'sysroot'], text=True).strip())
    standard = sysroot/'share/doc/rust/COPYRIGHT-library.html'
    if not standard.is_file():
        raise RuntimeError('Rust standard-library copyright notices are missing from toolchain')
    out.mkdir(parents=True, exist_ok=True)
    (out/'THIRD-PARTY-LICENSES.txt').write_text(''.join(parts))
    shutil.copyfile(standard, out/'RUST-STANDARD-LIBRARY-LICENSES.html')
    return len(packages)

if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--cargo', default=os.environ.get('CARGO', 'cargo'))
    parser.add_argument('--rustc', default=os.environ.get('RUSTC', 'rustc'))
    args = parser.parse_args()
    print('Collected notices for', collect(args.target,args.out,args.cargo,args.rustc), 'crates and Rust std.')
