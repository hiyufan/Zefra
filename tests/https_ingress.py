"""Rank real loopback TLS endpoints and export the recommended name for every client."""
from contextlib import contextmanager
import http.server
import json
import os
from pathlib import Path
import ssl
import subprocess
import tempfile
import threading
import time
import unittest
from unittest.mock import patch
import urllib.request

from workspace_db import BINARY, panel, workspace


class Proxy(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_HEAD(self):
        self.send_response(407)
        self.end_headers()

    def log_message(self, *args):
        pass


@contextmanager
def https_fixture(root):
    cert, key = root / "cert.pem", root / "key.pem"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                    "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost,DNS:slow.localhost",
                    "-keyout", key, "-out", cert], check=True, capture_output=True)
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(cert, key)
    names = []
    def record_sni(sock, name, context):
        names.append(name)
        if name == "slow.localhost":
            time.sleep(.12)
    tls.set_servername_callback(record_sni)
    class TlsServer(http.server.ThreadingHTTPServer):
        def finish_request(self, request, client_address):
            # Each test SNI has its own handshake delay, independent of other clients.
            try:
                with tls.wrap_socket(request, server_side=True) as secure:
                    super().finish_request(secure, client_address)
            except ssl.SSLError:
                pass  # The intentionally mismatched certificate is rejected by curl.

    with TlsServer(("127.0.0.1", 0), Proxy) as server:
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            catalog = root / "ingress.yaml"
            catalog.write_text(json.dumps([{"node": "edge-02", "inbound": "in-8080", "port": server.server_port,
                                            "domains": ["slow.localhost", "wrong.localhost", "localhost"]}]))
            with patch.dict(os.environ, {"ZEFRA_HTTPS_CATALOG": str(catalog), "CURL_CA_BUNDLE": str(cert)}):
                with panel(root / "panel.sqlite3") as url:
                    yield url, server.server_port, names
        finally:
            server.shutdown()
            worker.join()


class IngressComparison(unittest.TestCase):
    def test_node_cli_list_and_failure(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            candidates = root / "domains.txt"
            candidates.write_text("# local endpoints\nslow.localhost\nlocalhost\nLOCALHOST. # duplicate\nwrong.localhost\n")
            with https_fixture(root) as (_, port, names):
                cmd = [BINARY, "rank-sni", candidates, str(port)]
                report = json.loads(subprocess.check_output(cmd, timeout=15))
                self.assertEqual(report["recommended"], "localhost")
                self.assertEqual(len(report["results"]), 3)
                best = report["results"][0]
                self.assertGreaterEqual(best["spread_ms"], 0)
                self.assertEqual(best["http_version"], "1.1")
                self.assertEqual(names.count("localhost"), 3)
                candidates.write_text("wrong.localhost\n")
                failed = subprocess.run(cmd, capture_output=True, timeout=10)
                self.assertNotEqual(failed.returncode, 0)
                self.assertIsNone(json.loads(failed.stdout)["recommended"])

    def test_rank_and_export(self):
        with tempfile.TemporaryDirectory() as folder, https_fixture(Path(folder)) as (url, port, names):
            path = "/workspace/https-rank"
            selection = {"node": "edge-02", "inbound": "in-8080"}
            self.assertEqual(workspace(url, {**selection, "inbound": "other"}, path=path)[0], 400)
            self.assertEqual(workspace(url, {**selection, "domains": ["elsewhere.example"]}, path=path)[0], 422)
            self.assertEqual(names, [])
            status, result = workspace(url, selection, path=path)
            self.assertEqual((status, result["port"]), (200, port))
            first, second, failed = result["results"]
            self.assertEqual((first["domain"], second["domain"], failed["domain"]),
                             ("localhost", "slow.localhost", "wrong.localhost"))
            self.assertLess(first["median_ms"], second["median_ms"])
            self.assertIsNone(failed["median_ms"])
            self.assertIn("证书", failed["error"])
            self.assertCountEqual(names, ["localhost"] * 3 + ["slow.localhost"] * 3 + ["wrong.localhost"])
            profile = {"strategy": "backup", "entries": [{"name": "entry", "protocol": "http",
                       "host": first["domain"], "port": port, "tls": True}]}
            for client, expected in (("mihomo", "sni: localhost"), ("sing-box", '"server_name": "localhost"'),
                                     ("shadowrocket", f"https, localhost, {port}")):
                req = urllib.request.Request(url + "/clients/" + client, data=json.dumps(profile).encode(),
                                             headers={"Content-Type": "application/json", "Origin": url})
                with urllib.request.urlopen(req) as response:
                    self.assertIn(expected, response.read().decode())


if __name__ == "__main__":
    unittest.main()
