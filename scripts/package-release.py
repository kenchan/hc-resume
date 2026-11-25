#!/usr/bin/env python3
"""Package an already-built native Linux binary; never includes local state."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import subprocess
import tarfile
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
TARGETS = {'x86_64-unknown-linux-gnu': 62, 'aarch64-unknown-linux-gnu': 183}

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', required=True, choices=TARGETS)
    parser.add_argument('--binary', type=Path, default=ROOT/'target/release/hc-resume')
    parser.add_argument('--out', type=Path, default=ROOT/'dist/release')
    parser.add_argument('--tag', help='Require the version to match this Git tag')
    args = parser.parse_args()
    version = tomllib.loads((ROOT/'Cargo.toml').read_text())['package']['version']
    if not re.fullmatch(r'\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?', version):
        parser.error('unexpected package version')
    if args.tag and args.tag != 'v'+version:
        parser.error(f'tag {args.tag} does not match package v{version}')
    binary = args.binary.resolve()
    binary_bytes = binary.read_bytes()
    forbidden = {str(Path.home()).encode(), str(ROOT).encode()}
    if any(path in binary_bytes for path in forbidden if len(path) > 4):
        parser.error('binary embeds a builder directory; rebuild with make release')
    header = binary_bytes[:20]
    if header[:6] != b'\x7fELF\x02\x01' or int.from_bytes(header[18:20], 'little') != TARGETS[args.target]:
        parser.error('binary is not a little-endian ELF64 for the requested architecture')
    actual = subprocess.check_output([str(binary), '--version'], text=True).strip()
    if actual != f'hc-resume {version}':
        parser.error(f'binary version mismatch: {actual}')
    subprocess.run([str(binary), '--help'], check=True, stdout=subprocess.DEVNULL)
    args.out.mkdir(parents=True, exist_ok=True)
    stem = f'hc-resume-v{version}-{args.target}'
    archive = args.out / f'{stem}.tar.gz'
    commit = subprocess.run(['git','rev-parse','HEAD'], cwd=ROOT, capture_output=True, text=True)
    with tempfile.TemporaryDirectory(prefix='hc-package-') as temp:
        notices = Path(temp)/'notices'
        subprocess.run(['python3', str(ROOT/'scripts/license-notices.py'),
                        '--target', args.target, '--out', str(notices)], check=True)
        info = Path(temp)/'BUILD.json'
        info.write_text(json.dumps({'version':version, 'target':args.target,
                                    'commit':commit.stdout.strip() if commit.returncode == 0 else None,
                                    'libc':platform.libc_ver()}, indent=2)+'\n')
        with tarfile.open(archive, 'w:gz') as tar:
            def metadata(member):
                member.uid = member.gid = 0
                member.uname = member.gname = ''
                member.mode = 0o755 if member.isdir() or member.name.endswith('/hc-resume') else 0o644
                return member
            tar.add(binary, arcname=f'{stem}/hc-resume', filter=metadata)
            for name in ['LICENSE','README.md','README.ja.md','CHANGELOG.md','SECURITY.md','CONTRIBUTING.md','docs']:
                tar.add(ROOT/name, arcname=f'{stem}/{name}', filter=metadata)
            tar.add(info, arcname=f'{stem}/BUILD.json', filter=metadata)
            for notice in sorted(notices.iterdir()):
                tar.add(notice, arcname=f'{stem}/{notice.name}', filter=metadata)
        # Smoke-test the archived executable, including its executable permission.
        with tarfile.open(archive) as tar:
            tar.extractall(Path(temp)/'unpacked', filter='data')
        unpacked = Path(temp)/'unpacked'/stem/'hc-resume'
        assert subprocess.check_output([str(unpacked),'--version'],text=True).strip() == actual
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    checksum = args.out / f'{archive.name}.sha256'
    checksum.write_text(f'{digest}  {archive.name}\n')
    print(archive)
    print(checksum)

if __name__ == '__main__':
    main()
