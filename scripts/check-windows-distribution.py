"""Exercise the Windows installer with stand-ins for curl and minisign.

No network, real credentials, user's installation, PATH or application data are
used. The input binary must be built with ROOMKIT_RELEASE_BUILD=1.
"""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

binary = Path(sys.argv[1]).resolve()
version = subprocess.check_output([binary, '--version'], text=True).strip().split()[-1]
repository = Path(__file__).resolve().parent.parent
release_key = (repository / 'src' / 'updates' / 'release-key.pub').read_text().strip()

# A new Windows has no Visual C++ runtime.
assert b'VCRUNTIME140' not in binary.read_bytes().upper(), 'the binary needs the Visual C++ runtime'

# The installer must ask for the published files, over HTTPS alone.
CURL = r'''
import hashlib, os, pathlib, shutil, sys
args = sys.argv[1:]
url, = [arg for arg in args if arg.startswith('https://')]
site = 'https://github.com/roomkit-live/roomkit-code/releases/'
assert args[args.index('--proto') + 1] == '=https', args
if url == site + 'latest':
    assert args[args.index('-w') + 1] == '%{redirect_url}', args
    print(site + 'tag/v' + os.environ['FIXTURE_VERSION'], end='')
    sys.exit(0)
assert url.startswith(site + 'download/v' + os.environ['FIXTURE_VERSION'] + '/')
assert '--proto-redir' in args and '--max-filesize' in args, args
name = url.rsplit('/', 1)[1]
out = pathlib.Path(args[args.index('-o') + 1])
source = pathlib.Path(os.environ['FIXTURE_BINARY'])
if name.endswith('.minisig'):
    out.write_text('signature fixture')
elif name.endswith('.sha256'):
    digest = hashlib.sha256(source.read_bytes()).hexdigest()
    if os.environ.get('FIXTURE_CORRUPT'):
        digest = '0' * 64
    out.write_text(f'{digest}  {name[:-7]}\n', newline='\n')
else:
    shutil.copyfile(source, out)
'''
# It must hand minisign the repository's key, and stop when it refuses.
MINISIGN = r'''
import os, pathlib, sys
args = sys.argv[1:]
value = lambda flag: args[args.index(flag) + 1]
assert '-V' in args and '-H' in args and value('-P') == os.environ['FIXTURE_KEY'], args
assert value('-m').endswith('.exe.sha256') and value('-x') == value('-m') + '.minisig', args
assert pathlib.Path(value('-x')).read_text() == 'signature fixture'
sys.exit(1 if os.environ.get('FIXTURE_FORGED') else 0)
'''

with tempfile.TemporaryDirectory(prefix='roomkit-distribution-') as directory:
    root = Path(directory).resolve()
    fake, local, installed = (root / name for name in ('fake', 'local', 'local\\Programs\\roomkit-code'))
    fake.mkdir()
    local.mkdir()

    def stand_in(name, source):
        (fake / f'{name}.py').write_text(source)
        (fake / f'{name}.cmd').write_text(f'@"{sys.executable}" "%~dp0{name}.py" %*\n')

    stand_in('curl', CURL)
    stand_in('minisign', MINISIGN)
    system = Path(os.environ['SystemRoot']) / 'System32'
    env = {name: value for name, value in os.environ.items()
           if not name.upper().startswith(('ROOMKIT_', 'GH_', 'GITHUB_')) and name.upper() != 'PATH'}
    env.update(PATH=os.pathsep.join(map(str, (fake, system))), LOCALAPPDATA=str(local),
               FIXTURE_BINARY=str(binary), FIXTURE_VERSION=version, FIXTURE_KEY=release_key,
               ROOMKIT_NO_UPDATE_CHECK='true')
    powershell = system / 'WindowsPowerShell' / 'v1.0' / 'powershell.exe'

    def install(*arguments, **changes):
        return subprocess.run([powershell, '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
                               repository / 'install.ps1', *arguments],
                              env=dict(env, **changes), capture_output=True, text=True, errors='replace')

    def refused(result, message):
        assert result.returncode == 1 and message in result.stderr, result
        assert command.stat().st_ino == first, 'a refused release changed the installation'

    command = installed / 'roomkit-code.exe'
    result = install(version)
    assert result.returncode == 0 and '-AddToPath' in result.stdout, result
    assert subprocess.check_output([command, '--version'], env=env, text=True).strip() == f'roomkit-code {version}'
    first = command.stat().st_ino
    # The latest version is the same one: installing it again changes nothing.
    result = install()
    assert result.returncode == 0 and command.stat().st_ino == first, result
    versions = list((installed / '.roomkit-code' / 'versions').iterdir())
    assert [path.name.split('-')[0] for path in versions] == [version], versions

    refused(install(version, FIXTURE_CORRUPT='1'), 'Checksum verification failed')
    refused(install(version, FIXTURE_FORGED='1'), 'Release signature verification failed')
    refused(install(f'{version}\n{version}'), 'Expected a stable version')
    refused(install('../1.2.3'), 'Expected a stable version')
    # A minisign that cannot start checked nothing.
    (fake / 'minisign.cmd').unlink()
    (fake / 'minisign.exe').write_text('not a program')
    refused(install(version), 'minisign.exe')
    (fake / 'minisign.exe').unlink()
    refused(install(version), 'Install minisign')
    result = install('-AllowUnsigned', version)
    assert result.returncode == 0 and 'signature was not checked' in result.stdout + result.stderr, result

    # A program of the same name that the installer did not put there stays.
    external = root / 'external'
    external.mkdir()
    (external / 'roomkit-code.exe').write_text('external binary')
    result = install('-AllowUnsigned', version, ROOMKIT_CODE_BIN_DIR=str(external))
    assert result.returncode == 1 and 'is not managed' in result.stderr, result
    assert (external / 'roomkit-code.exe').read_text() == 'external binary'

    # The installed program knows its installation; the one it came from does not.
    result = subprocess.run([command, '--rollback', '--yes'], env=env, capture_output=True, text=True)
    assert result.returncode != 0 and 'No verified previous version' in result.stderr, result
    result = subprocess.run([binary, '--rollback', '--yes'], env=env, capture_output=True, text=True)
    assert result.returncode != 0 and 'not a managed installation' in result.stderr, result
    assert not (local / 'roomkit-code').exists(), 'the installer created application state'
print('Windows distribution checks passed: install, latest version, repeat install, corruption, required '
      'signatures and explicit checksum-only installation, external binary protection, rollback error.')
