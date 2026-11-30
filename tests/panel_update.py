"""Exercise an online upgrade with two real Linux binaries and an offline release fixture."""
import hashlib
import json
import os
from pathlib import Path
import platform
import secrets
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target/release/zefra"


def upcoming(root, current):
    major, minor, patch = current.split(".")
    version = f"{major}.{minor}.{int(patch) + 1}"
    source = root / "source"
    source.mkdir()
    for name in ["src", "web", "examples"]:
        (source / name).symlink_to(ROOT / name, target_is_directory=True)
    for name, prefix in [("Cargo.toml", 'name = "zefra"\n'), ("Cargo.lock", 'name = "zefra"\n')]:
        text = (ROOT / name).read_text()
        old = prefix + f'version = "{current}"'
        assert text.count(old) == 1
        (source / name).write_text(text.replace(old, prefix + f'version = "{version}"'))
    subprocess.run(["cargo", "build", "--offline", "--locked", "--release",
                    "--target-dir", str(source / "target")], cwd=source, check=True)
    return version, source / "target/release/zefra"


def run(root):
    current = subprocess.check_output([BINARY, "--version"], text=True).strip().split()[1]
    new_version, new_binary = upcoming(root, current)
    exe = root / "zefra"
    shutil.copy2(BINARY, exe)
    name = "zefra-linux-" + platform.machine()
    archive = root / name
    shutil.copyfile(new_binary, archive)
    metadata = root / "release.json"
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    asset = {"name": name, "size": archive.stat().st_size, "digest": "sha256:" + digest}
    release = {"tag_name": "v" + new_version, "draft": False, "prerelease": False, "assets": [asset]}
    metadata.write_text(json.dumps(release))
    curl = root / "curl"
    curl.write_text(f"""#!/bin/sh
set -eu
test -z "${{ZEFRA_UPDATE_TOKEN:-}}"
test -z "${{ZEFRA_SSH_CONTROL_TOKEN:-}}"
for url do :; done
case "$url" in
  https://api.github.com/repos/hiyufan/Zefra/releases/latest) cat '{metadata}' ;;
  https://github.com/hiyufan/Zefra/releases/download/v{new_version}/{name}) cat '{archive}' ;;
  *) exit 9 ;;
esac
printf '200' >&2
""")
    curl.chmod(0o700)
    token = secrets.token_urlsafe()
    backup = root / "zefra.previous"
    env = {**os.environ, "PATH": str(root) + os.pathsep + os.environ["PATH"], "ZEFRA_UPDATE_TOKEN": token,
           "ZEFRA_DB_PATH": str(root / "panel.sqlite3")}
    panel = subprocess.Popen([exe, "serve", "0", "--subscriptions", str(root / "profile.json")],
                             env=env, stderr=subprocess.PIPE, text=True)
    try:
        base = panel.stderr.readline().strip().split()[-1]
        def request(path, body=None, credential=None, method=None):
            headers = {"Origin": base, "Content-Type": "application/json"}
            if credential:
                headers["Authorization"] = "Bearer " + credential
            data = None if body is None else json.dumps(body).encode()
            req = urllib.request.Request(base + path, data=data, headers=headers, method=method)
            try:
                with urllib.request.urlopen(req, timeout=10) as response:
                    return response.status, response.read()
            except urllib.error.HTTPError as error:
                return error.code, error.read()

        workspace = {"manifest": (ROOT / "examples/fleet.yaml").read_text(), "reports": [],
                     "filename": "fleet.yaml", "source": "upgrade fixture"}
        assert request("/workspace", {"revision": 0, "workspace": workspace})[0] == 200
        before = json.loads(request("/workspace")[1])
        apply = "/panel/update/apply"
        check = "/panel/update/check"
        body = {"version": new_version}
        assert json.loads(request(check, method="POST")[1])["version"] == new_version
        assert request(apply, body)[0] == 401
        assert request(apply, {"version": current}, token)[0] == 409
        asset["digest"] = "sha256:" + "0" * 64
        metadata.write_text(json.dumps(release))
        assert request(apply, body, token)[0] == 502
        assert exe.read_bytes() == BINARY.read_bytes() and not backup.exists()
        asset["digest"] = "sha256:" + digest
        metadata.write_text(json.dumps(release))
        assert request(apply, body, token)[0] == 202
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            try:
                if json.loads(request("/panel/version")[1])["version"] == new_version:
                    break
            except OSError:
                pass
            time.sleep(.1)
        else:
            raise AssertionError("new version did not serve on the original port")
        assert panel.poll() is None and backup.read_bytes() == BINARY.read_bytes()
        assert json.loads(request("/workspace")[1]) == before
        assert json.loads(request("/subscriptions")[1]) is True
        assert json.loads(request(check, method="POST")[1])["status"] == "current"
    finally:
        panel.terminate()
        panel.wait(timeout=5)
    # A failed first bind in the freshly installed version restores its predecessor.
    with socket.create_server(("127.0.0.1", 0)) as occupied:
        failed = subprocess.run([exe, "serve", str(occupied.getsockname()[1])],
                                env={**env, "ZEFRA_RESTART_FROM_UPDATE": "1"},
                                capture_output=True, timeout=10)
        assert failed.returncode != 0 and exe.read_bytes() == BINARY.read_bytes()
    print("PASS verified upgrade, same-port restart, subscription settings, old binary recovery")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        run(Path(folder))
