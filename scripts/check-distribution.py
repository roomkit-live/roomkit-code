"""Exercise the real installer with local fake GitHub assets and a managed PTY.

No network, real credentials, user's installation or application data are used.
The input binary must be built with ROOMKIT_RELEASE_BUILD=1.
"""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import time

if len(sys.argv) > 1:
    binary = Path(sys.argv[1]).resolve()
else:
    metadata = json.loads(subprocess.check_output(['cargo', 'metadata', '--locked', '--no-deps', '--format-version', '1']))
    binary = Path(metadata['target_directory']) / 'debug' / 'roomkit-code'
version = subprocess.check_output([str(binary), '--version'], text=True).strip().split()[-1]
with tempfile.TemporaryDirectory(prefix='roomkit-distribution-') as directory:
    root = Path(directory)
    fixture_binary = root / 'release-binary'
    shutil.copy2(binary, fixture_binary)
    if len(sys.argv) == 1:
        # Keep the local debug fixture within the installer's release size limit.
        # An explicit release artifact goes through the installer byte-for-byte.
        subprocess.run(['strip', str(fixture_binary)], check=True)
        if sys.platform == 'darwin':
            subprocess.run(['codesign', '--force', '--sign', '-', str(fixture_binary)], check=True)
    home, bin_dir, fake, project = (root / name for name in ['home', 'bin', 'fake', 'project'])
    for path in [home, fake, project]: path.mkdir()
    gh = fake / 'gh'
    gh.write_text('''#!/usr/bin/env python3
import hashlib, os, pathlib, shutil, sys
args=sys.argv[1:]
if os.environ.get('FIXTURE_PUBLIC'): sys.exit(1)
if args[:2] == ['auth','status']: sys.exit(0)
if args[:1] == ['api']: print('v'+os.environ['FIXTURE_VERSION']); sys.exit(0)
if args[:2] == ['release','download']:
    out=pathlib.Path(args[args.index('--dir')+1])
    names=[args[i+1] for i, v in enumerate(args) if v=='--pattern']
    name=next(n for n in names if not n.endswith(('.sha256', '.minisig')))
    source=pathlib.Path(os.environ['FIXTURE_BINARY'])
    shutil.copyfile(source, out/name)
    digest=hashlib.sha256(source.read_bytes()).hexdigest()
    if os.environ.get('FIXTURE_CORRUPT'): digest='0'*64
    (out/(name+'.sha256')).write_text(f'{digest}  {name}\\n')
    asked=name+'.sha256.minisig' in names
    assert asked != bool(os.environ.get('FIXTURE_UNCHECKED')), 'the signature is asked for where minisign is installed, and only there'
    if asked: (out/(name+'.sha256.minisig')).write_text('signature fixture\\n')
    sys.exit(0)
sys.exit(1)
''')
    gh.chmod(0o755)
    curl = fake / 'curl'
    curl.write_text('''#!/usr/bin/env python3
import hashlib, json, os, pathlib, shutil, sys
args=sys.argv[1:]
urls=[arg for arg in args if arg.startswith('https://')]
assert len(urls)==1 and os.environ.get('FIXTURE_PUBLIC')
url=urls[0]
if url=='https://github.com/roomkit-live/roomkit-code/releases/latest':
    assert args[args.index('-w')+1]=='%{redirect_url}'
    print('https://github.com/roomkit-live/roomkit-code/releases/tag/v'+os.environ['FIXTURE_VERSION']); sys.exit(0)
assert url.startswith('https://github.com/roomkit-live/roomkit-code/releases/download/')
assert '--proto-redir' in args and '--max-filesize' in args
name=url.rsplit('/',1)[1]
out=pathlib.Path(args[args.index('-o')+1])
source=pathlib.Path(os.environ['FIXTURE_BINARY'])
if name.endswith('.minisig'): out.write_text('signature fixture\\n')
elif name.endswith('.sha256'):
    digest=hashlib.sha256(source.read_bytes()).hexdigest()
    if os.environ.get('FIXTURE_CORRUPT'): digest='0'*64
    out.write_text(f'{digest}  {name[:-7]}\\n')
else: shutil.copyfile(source,out)
''')
    curl.chmod(0o755)
    # A stand-in for minisign: the installer must hand it the repository's
    # key, the checksum file and its signature, and stop when it refuses.
    minisign = fake / 'minisign'
    minisign.write_text('''#!/usr/bin/env python3
import os, pathlib, sys
args=sys.argv[1:]
value=lambda flag: args[args.index(flag)+1]
assert '-V' in args and '-H' in args and value('-P')==os.environ['FIXTURE_KEY'], args
assert value('-m').endswith('.sha256') and value('-x')==value('-m')+'.minisig', args
assert pathlib.Path(value('-x')).read_text()=='signature fixture\\n'
sys.exit(1 if os.environ.get('FIXTURE_FORGED') else 0)
''')
    minisign.chmod(0o755)
    release_key = (Path(__file__).resolve().parent.parent / 'src' / 'updates' / 'release-key.pub').read_text().strip()
    env = {k:v for k,v in os.environ.items() if not k.startswith(('ROOMKIT_', 'GH_', 'GITHUB_', 'HERDR_'))}
    env.update(HOME=str(home), XDG_DATA_HOME=str(home/'data'), PATH=str(fake)+os.pathsep+os.environ['PATH'],
               ROOMKIT_CODE_BIN_DIR=str(bin_dir), FIXTURE_BINARY=str(fixture_binary), FIXTURE_VERSION=version,
               FIXTURE_KEY=release_key,
               TERM='xterm-256color', ROOMKIT_NO_UPDATE_CHECK='true')
    subprocess.run(['sh', 'install.sh', version], env=env, check=True)
    entry = bin_dir / 'roomkit-code'
    assert entry.is_symlink() and entry.resolve().is_file()
    assert subprocess.check_output([str(entry), '--version'], env=env, text=True).strip() == f'roomkit-code {version}'
    first = entry.resolve()
    subprocess.run(['sh', 'install.sh', version], env=env, check=True)
    assert entry.resolve() == first, 'same-version reinstall changed activation'
    bad = subprocess.run(['sh', 'install.sh', version], env=dict(env, FIXTURE_CORRUPT='1'), capture_output=True)
    assert bad.returncode != 0 and b'Checksum verification failed' in bad.stderr
    assert entry.resolve() == first
    # A checksum the release key did not sign installs nothing, whatever it says.
    bad = subprocess.run(['sh', 'install.sh', version], env=dict(env, FIXTURE_FORGED='1'), capture_output=True)
    assert bad.returncode != 0 and b'Release signature verification failed' in bad.stderr, bad.stderr
    assert entry.resolve() == first
    public_bin = root / 'public-bin'
    public_env = dict(env, FIXTURE_PUBLIC='1', ROOMKIT_CODE_BIN_DIR=str(public_bin))
    subprocess.run(['sh', 'install.sh'], env=public_env, check=True)
    public_entry = public_bin / 'roomkit-code'
    assert public_entry.is_symlink()
    assert subprocess.check_output([str(public_entry), '--version'], env=public_env, text=True).strip() == f'roomkit-code {version}'
    public_first = public_entry.resolve()
    bad = subprocess.run(['sh', 'install.sh'], env=dict(public_env, FIXTURE_CORRUPT='1'), capture_output=True)
    assert bad.returncode != 0 and b'Checksum verification failed' in bad.stderr
    assert public_entry.resolve() == public_first
    bad = subprocess.run(['sh', 'install.sh'], env=dict(public_env, FIXTURE_FORGED='1'), capture_output=True)
    assert bad.returncode != 0 and b'Release signature verification failed' in bad.stderr, bad.stderr
    assert public_entry.resolve() == public_first
    invalid = subprocess.run(['sh', 'install.sh', version + '\n' + version], env=env, capture_output=True)
    assert invalid.returncode != 0 and b'Expected a stable version' in invalid.stderr
    minisign.unlink()
    # Make absence deterministic even on a host with minisign installed.
    for name in ('sh', 'uname', 'grep', 'mktemp', 'rm', 'cut', 'chmod', 'python3', 'sha256sum', 'shasum'):
        if found := shutil.which(name):
            (fake / name).symlink_to(found)
    unchecked_env = dict(env, PATH=str(fake), FIXTURE_UNCHECKED='1')
    refused = subprocess.run(['sh', 'install.sh', version], env=unchecked_env, capture_output=True)
    assert refused.returncode != 0 and b'Install minisign' in refused.stderr
    unchecked = subprocess.run(['sh', 'install.sh', '--allow-unsigned', version], env=unchecked_env, capture_output=True)
    assert unchecked.returncode == 0 and b'signature was not checked' in unchecked.stderr, unchecked.stderr
    signatures = 'required signatures and explicit checksum-only installation'
    external = root / 'external'; external.mkdir(); (external/'roomkit-code').write_text('external binary')
    bad = subprocess.run([str(fixture_binary), '--install-dir', str(external)], env=env, capture_output=True)
    assert bad.returncode != 0 and (external/'roomkit-code').read_text() == 'external binary'
    if '--desktop' in sys.argv[2:] and sys.platform == 'linux':
        managed = bin_dir / '.roomkit-code' / 'desktop'
        # A second installation must respect the existing desktop registration.
        for destination, source in [('applications/live.roomkit.Code.desktop', 'live.roomkit.Code.desktop'),
                                    ('icons/hicolor/scalable/apps/live.roomkit.Code.svg', 'roomkit-mark.svg')]:
            link = home / 'data' / destination
            assert link.is_symlink() and link.resolve() == managed / source and link.is_file()
        assert not (home/'data'/'roomkit-code').exists(), 'installer created application state'
    else:
        assert not (home/'data').exists(), 'installer must not load providers or create sessions'
    env.pop('DISPLAY', None)
    env.pop('WAYLAND_DISPLAY', None)

    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 40, 140, 0, 0))
    original = termios.tcgetattr(slave)
    process = subprocess.Popen([str(entry), str(project), '--no-update-check', '--no-herdr', '--no-terminal-status', '--color', 'never'],
                               stdin=slave, stdout=slave, stderr=slave, start_new_session=True, env=env)
    output = bytearray()
    def wait(text, after=0):
        deadline=time.monotonic()+20
        while text.encode() not in re.sub(rb'\x1b\[[0-?]*[ -/]*[@-~]', b'', output[after:]):
            if time.monotonic()>deadline or process.poll() is not None: raise AssertionError(f'Missing {text}: {output[-5000:]!r}')
            if select.select([master],[],[],0.05)[0]: output.extend(os.read(master,65536))
    try:
        wait(f'v{version}')
        offset=len(output); os.write(master,b'/voice settings\r')
        wait('Speaker or headphones', offset)
        offset=len(output); os.write(master,b'\x1b')
        wait('Tab commands', offset)
        offset=len(output); os.write(master,b'/update rollback\r')
        wait('Could not complete this operation',offset)
        offset=len(output); os.write(master,b'\x1b')
        wait('Tab commands', offset)
        os.write(master,b'\x04')
        deadline=time.monotonic()+10
        while process.poll() is None and time.monotonic()<deadline:
            if select.select([master],[],[],0.05)[0]: output.extend(os.read(master,65536))
        assert process.poll()==0
        assert termios.tcgetattr(slave)==original
        if path := os.environ.get('ROOMKIT_DISTRIBUTION_CAPTURE'): Path(path).write_bytes(output)
    finally:
        if process.poll() is None: process.kill(); process.wait()
        os.close(master); os.close(slave)
print(f'Distribution checks passed: anonymous curl and authenticated gh installs, latest version, repeat install, corruption, {signatures}, external binary protection, welcome version, voice settings, rollback error and terminal restoration.')
