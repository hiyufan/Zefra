"""Exercise the release server's request policy and bounded TLS diagnostics on loopback."""
import concurrent.futures
import http.client
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import unittest

ZEFRA = Path(__file__).resolve().parents[1] / "target/release/zefra"


class PanelAccess(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        profile = Path(directory.name) / "profile.json"
        profile.write_text(json.dumps({"strategy": "backup", "entries": [
            {"name": "test", "host": "localhost", "port": 1080, "protocol": "socks5"}]}))
        self.feed_host = "feed.example:8443"
        panel = subprocess.Popen([ZEFRA, "serve", "0", "--subscriptions", profile],
                                 env={**os.environ, "ZEFRA_SUBSCRIPTION_HOST": self.feed_host,
                                      "ZEFRA_DB_PATH": str(Path(directory.name) / "panel.sqlite3")},
                                 stderr=subprocess.PIPE, text=True)
        self.addCleanup(panel.stderr.close)
        self.addCleanup(panel.wait)
        self.addCleanup(panel.terminate)
        self.port = int(re.fullmatch(r"Zefra http://127\.0\.0\.1:(\d+)\n", panel.stderr.readline())[1])
        self.host = f"127.0.0.1:{self.port}"

    def request(self, method, path, host=None, headers=None, body=None):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        try:
            conn.request(method, path, body=json.dumps(body) if body is not None else None,
                         headers={"Host": host or self.host, "Content-Type": "application/json", **(headers or {})})
            response = conn.getresponse()
            response.read()
            return response.status
        finally:
            conn.close()

    def test_host_origin_and_subscription_scope(self):
        local_origin = {"Origin": "http://" + self.host}
        node = {"name": "local", "driver": "xray", "inbounds": []}
        self.assertEqual(self.request("GET", "/nodes"), 200)
        self.assertEqual(self.request("POST", "/diagnostics/ports", headers=local_origin, body=node), 200)
        for host in ("foreign.example", "foreign.example@localhost", "localhost:bad"):
            self.assertEqual(self.request("GET", "/nodes", host), 403)
        for headers in ({}, {"Origin": "null"}, {"Origin": "http://localhost:1234"},
                        {**local_origin, "Forwarded": "for=example"}):
            self.assertEqual(self.request("POST", "/diagnostics/ports", headers=headers), 403)
        for name in ("mihomo", "sing-box", "shadowrocket"):
            path = "/subscriptions/" + name
            self.assertEqual(self.request("GET", path), 200)
            for method in ("GET", "HEAD"):
                self.assertEqual(self.request(method, path, self.feed_host, {"X-Forwarded-Proto": "https"}), 200)
            self.assertEqual(self.request("GET", path, "foreign.example"), 403)
            self.assertEqual(self.request("GET", path, "feed.example"), 403)
            self.assertEqual(self.request("POST", path, self.feed_host), 403)
        for path in ("/subscriptions", "/subscriptions/other", "/ssh/options", "/nodes", "/workspace"):
            self.assertEqual(self.request("GET", path, self.feed_host), 403)
        self.assertEqual(self.request("POST", "/diagnostics/sni", self.feed_host, local_origin), 403)

    def test_tls_concurrency(self):
        with socket.create_server(("127.0.0.1", 0)) as listener:
            listener.settimeout(4)
            def check():
                return self.request("POST", "/diagnostics/sni", headers={"Origin": "http://" + self.host},
                                    body={"domain": "test.example", "port": listener.getsockname()[1]})
            with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
                results = [pool.submit(check) for _ in range(4)]
                peers = []
                try:
                    for _ in results:
                        peers.append(listener.accept()[0])
                    self.assertEqual(check(), 429)
                finally:
                    for peer in peers:
                        peer.close()
                self.assertTrue(all(result.result() == 400 for result in results))
            port = listener.getsockname()[1]
        self.assertEqual(self.request("POST", "/diagnostics/sni", headers={"Origin": "http://" + self.host},
                                      body={"domain": "test.example", "port": port}), 400)


if __name__ == "__main__":
    unittest.main()
