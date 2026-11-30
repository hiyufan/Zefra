"""Test both upstream protocols with real cores. Stop the exit to detect direct bypass."""
import contextlib
import http.server
import json
import socket
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path

from native_smoke import CORES, Origin, ZEFRA


LISTEN = "127.0.0.1"


@contextlib.contextmanager
def running(node, folder, reserved):
    manifest = folder / (node["name"] + ".json")
    manifest.write_text(json.dumps({"version": 1, "nodes": [node]}))
    core = node["driver"]
    _, args, filename = CORES[core]
    config = folder / (node["name"] + "-" + filename)
    subprocess.run([ZEFRA, "stage", manifest, node["name"], config], check=True,
                   stdout=subprocess.DEVNULL)
    with (folder / (node["name"] + ".log")).open("w+") as log:
        for sock in reserved:
            sock.close()
        process = subprocess.Popen([core, *args, config], stdout=log, stderr=log)
        try:
            yield process
        except Exception:
            log.seek(0)
            print(log.read())
            raise
        finally:
            if process.poll() is None:
                process.terminate()
            process.wait(timeout=5)


def request(port, origin):
    return subprocess.run(["curl", "--silent", "--show-error", "--fail", "--max-time", "2",
                           "--noproxy", "", "--proxytunnel", "--proxy", f"http://{LISTEN}:{port}",
                           f"http://127.0.0.1:{origin}/"], capture_output=True)


class RelayTest(unittest.TestCase):
    def test_proxy_routes_and_unmatched_direct(self):
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Origin) as origin:
            threading.Thread(target=origin.serve_forever, daemon=True).start()
            try:
                for core in CORES:
                    with self.subTest(core=core), tempfile.TemporaryDirectory() as temp:
                        with contextlib.ExitStack() as stack:
                            reserved = [stack.enter_context(socket.socket()) for _ in range(5)]
                            for sock in reserved:
                                sock.bind((LISTEN, 0))
                            self.check_routes(core, origin.server_port, Path(temp), reserved)
            finally:
                origin.shutdown()

    def test_invalid_route_references(self):
        with tempfile.TemporaryDirectory() as temp:
            manifest = Path(temp) / "fleet.json"
            rule = {"inbound": "staff", "outbound": "direct"}
            for routes in ([{**rule, "inbound": "missing"}], [{**rule, "outbound": "missing"}],
                           [rule, rule]):
                with self.subTest(routes=routes):
                    node = {"name": "relay", "driver": "xray", "inbounds": [
                        {"tag": "staff", "protocol": "http", "port": 8080}], "routes": routes}
                    manifest.write_text(json.dumps({"version": 1, "nodes": [node]}))
                    result = subprocess.run([ZEFRA, "render", manifest, "relay"], capture_output=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertEqual(result.stdout, b"")

    def check_routes(self, core, origin, temp, reserved):
        http, socks, *ports = [sock.getsockname()[1] for sock in reserved]
        def upstream(protocol, port):
            return {"name": "exit-" + protocol, "driver": "shoes",
                    "inbounds": [{"protocol": protocol, "listen": LISTEN, "port": port}]}
        node = {"name": "relay", "driver": core,
                "inbounds": [{"protocol": "http", "tag": f"in-{n}", "listen": LISTEN, "port": p}
                             for n, p in enumerate(ports)],
                "outbounds": [{"tag": protocol, "protocol": protocol, "host": LISTEN, "port": port}
                              for protocol, port in (("http", http), ("socks5", socks))],
                "routes": [{"inbound": "in-0", "outbound": "http"},
                           {"inbound": "in-1", "outbound": "socks5"}]}
        with running(node, temp, reserved[2:]) as relay:
            with running(upstream("http", http), temp, reserved[:1]), running(upstream("socks5", socks), temp, reserved[1:2]) as socks_exit:
                for port in ports:
                    deadline = time.monotonic() + 5
                    while True:
                        result = request(port, origin)
                        if result.returncode == 0:
                            self.assertEqual(result.stdout, b"zefra-origin")
                            break
                        if relay.poll() is not None or time.monotonic() >= deadline:
                            self.fail(result.stderr.decode())
                        time.sleep(.05)
                socks_exit.terminate()
                socks_exit.wait(timeout=5)
                self.assertNotEqual(request(ports[1], origin).returncode, 0)
                self.assertEqual(request(ports[0], origin).stdout, b"zefra-origin")
            for port in ports[:2]:
                self.assertNotEqual(request(port, origin).returncode, 0)
            self.assertEqual(request(ports[2], origin).stdout, b"zefra-origin")


if __name__ == "__main__":
    unittest.main()
