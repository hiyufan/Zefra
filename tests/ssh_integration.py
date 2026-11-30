"""Exercise onboarding with an ephemeral SSH server, keys and remote home. Requires asyncssh and OpenSSH."""
import asyncio
import hashlib
import json
import os
from pathlib import Path
import secrets
import sys
import shutil
import socket
import tempfile
import urllib.error
import urllib.request

import asyncssh

ZEFRA = Path(__file__).resolve().parents[1] / "target/release/zefra"


async def main():
    password = secrets.token_urlsafe()
    operator = secrets.token_urlsafe()
    key = asyncssh.generate_private_key("ssh-ed25519")
    server_key = asyncssh.generate_private_key("ssh-ed25519")

    class Server(asyncssh.SSHServer):
        def begin_auth(self, username):
            return True

        def password_auth_supported(self):
            return True

        def public_key_auth_supported(self):
            return True

        def validate_password(self, username, offered):
            return username == "operator" and offered == password

        def validate_public_key(self, username, offered):
            return username == "operator" and offered == key.convert_to_public()

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        machine = root / "machine"
        machine.mkdir()
        async def command(session):
            data = await session.stdin.read()
            proc = await asyncio.create_subprocess_exec(
                "sh", "-c", session.command, cwd=machine,
                env={"PATH":"/usr/bin:/bin", "HOME": str(machine)},
                stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE,
            )
            stdout, stderr = await proc.communicate(data)
            session.stdout.write(stdout)
            session.stderr.write(stderr)
            session.exit(proc.returncode)

        # The fixture's host database and login identity are separate from the operator's.
        client_key = root / "id"; key.write_private_key(client_key); client_key.chmod(0o600)
        hosts = root / "known_hosts"
        config = root / "config"
        config.write_text(f"Host *\n UserKnownHostsFile {hosts}\n GlobalKnownHostsFile /dev/null\n IdentityFile {client_key}\n IdentitiesOnly yes\n")
        ssh = shutil.which("ssh")
        assert ssh, "OpenSSH client is required"
        wrapper = root / "ssh"
        # Append the fixture defaults after production options (OpenSSH takes the first value).
        wrapper.write_text(f"""#!{sys.executable}
import os, sys
args = sys.argv[1:]
end = args.index("--")
os.execv({ssh!r}, [{ssh!r}, "-F", {str(config)!r}, *args[:end],
    "-o", {"UserKnownHostsFile="+str(hosts)!r}, "-o", "GlobalKnownHostsFile=/dev/null", *args[end:]])
""")
        wrapper.chmod(0o700)
        packages=root/"packages"
        import platform
        artifact=packages/("linux-"+platform.machine())/"zefra"
        artifact.parent.mkdir(parents=True)
        shutil.copyfile(ZEFRA, artifact)
        async with await asyncssh.create_server(Server, "127.0.0.1", 0, server_host_keys=[server_key], process_factory=command, encoding=None) as remote:
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0)); port = sock.getsockname()[1]
            url = f"http://127.0.0.1:{port}"
            env = {**os.environ, "PATH":str(root)+":"+os.environ["PATH"], "ZEFRA_DB_PATH":str(root/"panel.sqlite3"), "ZEFRA_AGENT_DIR":str(packages),"ZEFRA_SSH_CONTROL_TOKEN":operator}
            panel = await asyncio.create_subprocess_exec(ZEFRA,"serve",str(port),env=env,stderr=asyncio.subprocess.PIPE)
            try:
                await asyncio.wait_for(panel.stderr.readline(),5)
                login={"cores":[], "host":"127.0.0.1","port":remote.get_port(),"user":"operator","password":password}
                def http(path, body, origin, token):
                    payload = b"" if body is None else json.dumps(body).encode()
                    req=urllib.request.Request(url+path,data=payload,headers={
                        "Origin":origin,"Content-Type":"application/json","Authorization":"Bearer "+token})
                    try:
                        with urllib.request.urlopen(req,timeout=120) as response:
                            return response.status,json.load(response)
                    except urllib.error.HTTPError as e:
                        return e.code,e.read().decode()
                async def request(path="/ssh/connect",body=None,origin=url,token=operator):
                    return await asyncio.to_thread(http,path,login if body is None else body,origin,token)
                # Origin is checked before a request body is read.
                code, _ = await asyncio.to_thread(http, "/ssh/connect", None, "http://example.org", operator)
                assert code == 403
                assert (await request(token="wrong"))[0]==401
                assert (await request(body={**login,"host":"-V"}))[0]==400
                code,challenge=await request()
                assert code==200 and challenge["status"]=="verify_host", (code,challenge)
                assert challenge["fingerprint"]==server_key.get_fingerprint()
                assert not (machine/".local").exists()
                code,again=await request(body={**login, "fingerprint":"SHA256:mismatch"})
                assert code==200 and again==challenge and not (machine/".local").exists()
                login["fingerprint"]=challenge["fingerprint"]
                code,reply=await request(body={**login,"password":"incorrect"})
                assert code==400 and "登录被拒绝" in reply,(code,reply)
                code,reply=await request()
                assert code==200 and reply["installed"] and reply["machine"]["platform"]=="linux",(code,reply)
                dest=machine/".local/share/zefra/bin/zefra"
                digest=hashlib.sha256(dest.read_bytes()).digest()
                assert digest==hashlib.sha256(artifact.read_bytes()).digest()
                stamp=dest.stat().st_mtime_ns
                if os.environ.get("ZEFRA_TEST_DEFAULT_CORE"):
                    default_login = {key: value for key, value in login.items() if key != "cores"}
                    code, reply = await request(body=default_login)
                    assert code == 200 and "shoes" in reply["machine"]["cores"], (code, reply)
                    assert (dest.parent / "shoes").is_file() and dest.stat().st_mtime_ns == stamp
                login.pop("fingerprint");login.pop("password")
                code,reply=await request()
                assert code==200 and not reply["installed"] and dest.stat().st_mtime_ns==stamp,(code,reply)
                code,reply=await request("/ssh/status")
                assert code==200 and reply["machine"]["hostname"],(code,reply)
                artifact.write_bytes(b"#!/bin/sh\nexit 1\n")
                code,_=await request()
                assert code==400 and dest.stat().st_mtime_ns==stamp and not list(dest.parent.glob(".install-*"))
                if os.environ.get("ZEFRA_SSH_BROWSER_TEST"):
                    dest.unlink()
                    hosts.unlink()
                    shutil.copyfile(ZEFRA,artifact)
                    ui=await asyncio.create_subprocess_exec("node",os.environ["ZEFRA_SSH_BROWSER_TEST"],env={
                        **os.environ,"TEST_PANEL":url,"TEST_SSH_PORT":str(remote.get_port()),"TEST_SSH_PASSWORD":password,"TEST_OPERATOR":operator})
                    assert await ui.wait()==0
                old=asyncssh.generate_private_key("ssh-ed25519").export_public_key().decode().strip()
                hosts.write_text(f"[127.0.0.1]:{remote.get_port()} {old}\n")
                code,reply=await request("/ssh/status")
                assert code==400 and "密钥已变化" in reply,(code,reply)
                panel.terminate()
                await panel.wait()
                env.pop("ZEFRA_SSH_CONTROL_TOKEN")
                panel=await asyncio.create_subprocess_exec(ZEFRA,"serve",str(port),env=env,stderr=asyncio.subprocess.PIPE)
                await asyncio.wait_for(panel.stderr.readline(),5)
                assert (await request("/ssh/status",token=""))[0]==403
                controller_trust=hosts.read_bytes()
                code,challenge=await request("/ssh/status",body={**login,"password":password},token="")
                assert code==200 and challenge["fingerprint"]==server_key.get_fingerprint()
                pin=challenge["fingerprint"]
                code,reply=await request("/ssh/status",body={**login,"password":"incorrect","fingerprint":pin},token="")
                assert code==400 and "登录被拒绝" in reply and hosts.read_bytes()==controller_trust,(code,reply)
                code,reply=await request("/ssh/status",body={**login,"password":password,"fingerprint":old},token="")
                assert code==400 and "指纹不符" in reply,(code,reply)
                code,reply=await request("/ssh/status",body={**login,"password":password,"fingerprint":pin},token="")
                assert code==200 and reply["machine"]["hostname"],(code,reply)
                assert hosts.read_bytes()==controller_trust
                print("PASS password-only controller, password and key SSH, fingerprint confirmation, install/reuse/status, broken upgrade, host key change, and HTTP access checks")
            finally:
                if panel.returncode is None:
                    panel.terminate()
                    await panel.wait()


if __name__ == "__main__":
    asyncio.run(main())
