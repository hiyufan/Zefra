"""Publish over two SSH sessions using real Shoes processes and a user-service fixture."""

import asyncio
from contextlib import AsyncExitStack
import json
import os
from pathlib import Path
import secrets
import shutil
import signal
import socket
import sys
import tempfile
import urllib.request

import asyncssh

from workspace_db import BINARY, panel, workspace


# Only the service manager is substituted so the test never modifies the user's services.
SYSTEMCTL = """
import os, signal, subprocess, sys, time
from pathlib import Path
home = Path.home()
args = sys.argv[2:]
pidfile = home / 'service.pid'
if args[0] == 'show':
    print(pidfile.read_text() if '--value' in args else 'Version=fixture')
elif args[0] == 'is-active':
    os.kill(int(pidfile.read_text()), 0)
elif args[0] in ('restart', 'disable'):
    if pidfile.exists():
        pid = int(pidfile.read_text())
        os.kill(pid, signal.SIGTERM)
        for _ in range(100):
            stat = Path(f'/proc/{pid}/stat')
            if not stat.exists() or stat.read_text().split()[2] == 'Z':
                break
            time.sleep(.01)
        pidfile.unlink()
    if args[0] == 'restart':
        if (home/'fail-once').exists():
            (home/'fail-once').unlink()
            sys.exit(1)
        key = args[-1].removeprefix('zefra-node-').removesuffix('.service')
        with open(home/'proxy.log', 'ab') as log:
            process = subprocess.Popen([home/'.local/share/zefra/bin/zefra', 'run-managed', key],
                                       stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                                       start_new_session=True)
        pidfile.write_text(str(process.pid))
elif args[0] not in ('enable', 'daemon-reload'):
    sys.exit(1)
"""


def available_port(host):
    with socket.socket() as sock:
        sock.bind((host, 0))
        return sock.getsockname()[1]


async def bind_machine(stack, root, name, shoes, password):
    home = root / name
    directory = home / '.local/share/zefra/bin'
    directory.mkdir(parents=True)
    (directory / 'zefra').symlink_to(BINARY)
    (directory / 'shoes').symlink_to(shoes)
    host_key = asyncssh.generate_private_key('ssh-ed25519')

    class Server(asyncssh.SSHServer):
        def begin_auth(self, username):
            return True

        def password_auth_supported(self):
            return True

        def validate_password(self, username, offered):
            return username == 'operator' and offered == password

    async def command(session):
        proc = await asyncio.create_subprocess_exec(
            'sh', '-c', session.command, cwd=home,
            env={'HOME': str(home), 'PATH': f'{root}/bin:/usr/bin:/bin'},
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE,
        )
        stdout, stderr = await proc.communicate(await session.stdin.read())
        session.stdout.write(stdout)
        session.stderr.write(stderr)
        session.exit(proc.returncode)

    remote = await stack.enter_async_context(await asyncssh.create_server(
        Server, '127.0.0.1', 0, server_host_keys=[host_key], process_factory=command, encoding=None,
    ))

    def stop_service():
        pidfile = home / 'service.pid'
        if pidfile.exists():
            try:
                os.kill(int(pidfile.read_text()), signal.SIGTERM)
            except ProcessLookupError:
                pass

    stack.callback(stop_service)
    return {'node': name, 'host': '127.0.0.1', 'user': 'operator', 'port': remote.get_port(),
            'auth': 'password', 'checkedAt': 100, 'fingerprint': host_key.get_fingerprint(),
            'machine': {'hostname': name, 'arch': os.uname().machine, 'platform': 'linux',
                        'version': '0.1.0', 'cores': ['shoes']}}


def publish(base, revision, passwords, restore=None):
    body = {'chain': 'office', 'revision': revision, 'passwords': passwords, 'restore': restore}
    req = urllib.request.Request(base + '/workspace/publish', data=json.dumps(body).encode(),
                                 headers={'Content-Type': 'application/json', 'Origin': base})
    with urllib.request.urlopen(req, timeout=90) as response:
        return json.load(response)


def exercise(root, bindings, passwords):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as route:
        route.connect(('192.0.2.1', 9))
        private_ip = route.getsockname()[0]
    nodes = [{'name': name, 'driver': 'shoes'} for name in passwords]
    hops = [{'node': name, 'protocol': proto, 'port': available_port(ip), 'listen': ip}
            for name, proto, ip in [('entry', 'socks5', '127.0.0.1'), ('exit', 'http', private_ip)]]
    manifest = {'version': 1, 'nodes': nodes, 'chains': [{'name': 'office', 'hops': hops}]}
    doc = {'manifest': json.dumps(manifest), 'reports': [], 'machines': bindings,
           'filename': 'fleet.yaml', 'source': 'test', 'edited': False}
    db = root / 'workspace.sqlite3'
    with panel(db) as base:
        assert workspace(base, {'revision': 0, 'workspace': doc}) == (200, 1)
        first = publish(base, 1, passwords)
        assert first['status'] == '已验证', first
        rev = first['workspace_revision']
        reports = workspace(base)[1]['workspace']['reports']
        assert len(reports) == 2 and all(r['desired_sha256'] == r['disk_sha256'] for r in reports)
        (root / 'entry/fail-once').touch()
        failed = publish(base, rev, passwords)
        assert failed['status'] == '已撤回' and 'entry' in failed['message'], failed
        assert all(n['active'] == first['id'] for n in failed['nodes']), failed
        for name in passwords:
            current, = (root / name / '.local/share/zefra/services').glob('*/current')
            assert os.readlink(current) == first['id']
        latest = publish(base, rev, passwords)
        assert latest['status'] == '已验证', latest
    with panel(db) as base:
        assert workspace(base, path='/workspace/publish?chain=office')[1] == latest
        restored = publish(base, latest['workspace_revision'], passwords, latest['id'])
        assert restored['status'] == '已撤回', restored
        assert all(n['active'] == first['id'] for n in restored['nodes'])
        assert not workspace(base)[1]['workspace']['reports']


async def main():
    shoes = Path(os.environ.get('ZEFRA_TEST_SHOES') or shutil.which('shoes') or '').resolve()
    assert shoes.is_file(), 'install Shoes or set ZEFRA_TEST_SHOES to the binary'
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        (root / 'bin').mkdir()
        systemctl = root / 'bin/systemctl'
        systemctl.write_text(f'#!{sys.executable}\n' + SYSTEMCTL)
        systemctl.chmod(0o700)
        async with AsyncExitStack() as stack:
            passwords = {name: secrets.token_urlsafe() for name in ('entry', 'exit')}
            bindings = [await bind_machine(stack, root, name, shoes, password)
                        for name, password in passwords.items()]
            await asyncio.to_thread(exercise, root, bindings, passwords)
    print('PASS two-node SSH publish, native Shoes routing, failed activation rollback and persisted recovery')


if __name__ == '__main__':
    asyncio.run(main())
