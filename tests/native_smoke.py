"""Exercise both scenarios with the installed native cores, entirely on loopback."""
import contextlib
import hashlib
import http.server
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time
import unittest

ZEFRA = Path(__file__).resolve().parents[1] / "target/release/zefra"
CORES = {
    "xray": (["run", "-test", "-c"], ["run", "-c"], "xray.json"),
    "sing-box": (["check", "-c"], ["run", "-c"], "sing-box.json"),
    "shoes": (["check"], ["-t", "1"], "config.yaml"),
}


class Origin(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"zefra-origin")

    def log_message(self, *args):
        pass


class DriverTest(unittest.TestCase):
    def test_forwarding(self):
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Origin) as origin:
            threading.Thread(target=origin.serve_forever, daemon=True).start()
            try:
                for core in CORES:
                    with self.subTest(core=core), tempfile.TemporaryDirectory() as temp:
                        self.exercise(core, origin.server_port, Path(temp))
            finally:
                origin.shutdown()

    def exercise(self, core, origin_port, temp):
        check, run, filename = CORES[core]
        with contextlib.ExitStack() as stack:
            listeners = [stack.enter_context(socket.socket()) for _ in range(2)]
            for listener in listeners:
                listener.bind(("127.0.0.1", 0))
            inbounds = [{"protocol": p, "port": s.getsockname()[1]}
                        for p, s in zip(("http", "socks5"), listeners)]
        manifest = temp / "fleet.yaml"
        node = {"name": "test", "driver": core, "inbounds": inbounds}
        manifest.write_text(json.dumps({"version": 1, "nodes": [node]}))
        config = temp / filename
        subprocess.run([ZEFRA, "check-ports", manifest, "test"], check=True)
        def node_command(command):
            return json.loads(subprocess.check_output([ZEFRA, command, manifest, "test", config]))

        self.assertIsNone(node_command("inspect")["disk_sha256"])
        receipt = node_command("stage")
        self.assertEqual(receipt["result"], "written")
        digest = hashlib.sha256(config.read_bytes()).hexdigest()
        self.assertEqual(receipt["sha256"], digest)
        inode = config.stat().st_ino
        self.assertEqual(node_command("stage")["result"], "unchanged")
        self.assertEqual(config.stat().st_ino, inode)

        # Failure to validate the candidate must preserve the previous bytes.
        config.write_text("previous deployment")
        self.assertNotEqual(node_command("inspect")["disk_sha256"], digest)
        rejected = subprocess.run([ZEFRA, "stage", manifest, "test", config],
                                  env={**os.environ, "PATH": str(temp)}, capture_output=True)
        self.assertNotEqual(rejected.returncode, 0)
        validator = temp / core
        validator.write_text("#!/bin/sh\necho native-rejection >&2\nexit 1\n")
        validator.chmod(0o700)
        rejected = subprocess.run([ZEFRA, "stage", manifest, "test", config],
                                  env={**os.environ, "PATH": str(temp)}, capture_output=True)
        self.assertNotEqual(rejected.returncode, 0)
        self.assertIn(b"native-rejection", rejected.stderr)
        self.assertEqual(config.read_text(), "previous deployment")
        subprocess.run([ZEFRA, "apply", manifest, "test", config], check=True)
        self.assertEqual(config.read_bytes(), subprocess.check_output([ZEFRA, "render", manifest, "test"]))
        subprocess.run([core, *check, config], check=True)
        with (temp / "core.log").open("w+") as log:
            proc = subprocess.Popen([core, *run, config], stdout=log, stderr=log)
            try:
                for inbound in inbounds:
                    proxy = f"{inbound['protocol']}://127.0.0.1:{inbound['port']}"
                    request = ["curl", "--fail", "--silent", "--show-error", "--max-time", "2",
                               "--noproxy", "", "--proxytunnel", "--proxy", proxy,
                               f"http://127.0.0.1:{origin_port}"]
                    deadline = time.monotonic() + 5
                    while True:
                        response = subprocess.run(request, capture_output=True)
                        if response.returncode == 0:
                            self.assertEqual(response.stdout, b"zefra-origin")
                            break
                        if proc.poll() is not None or time.monotonic() >= deadline:
                            self.fail(response.stderr.decode())
                        time.sleep(.05)
                subprocess.run([ZEFRA, "health", manifest, "test"], check=True)
                report = node_command("inspect")
                self.assertEqual(report["disk_sha256"], report["desired_sha256"])
                self.assertEqual(report["listeners"], [
                    {"port": entry["port"], "reachable": True} for entry in inbounds
                ])
                self.assertNotEqual(subprocess.run([ZEFRA, "check-ports", manifest, "test"],
                                                   capture_output=True).returncode, 0)
            except Exception:
                log.seek(0)
                print(log.read())
                raise
            finally:
                proc.terminate()
                proc.wait(timeout=5)
        # A malformed deployment must preserve the previous artifact.
        previous = config.read_bytes()
        node["inbounds"].append(inbounds[0])
        manifest.write_text(json.dumps({"version": 1, "nodes": [node]}))
        self.assertNotEqual(subprocess.run([ZEFRA, "apply", manifest, "test", config],
                                           capture_output=True).returncode, 0)
        self.assertEqual(config.read_bytes(), previous)


if __name__ == "__main__":
    unittest.main()
