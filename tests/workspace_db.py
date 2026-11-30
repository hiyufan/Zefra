"""Check persistence, optimistic writes and credential handling through the release server."""
import base64
import json
import os
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path
import secrets
import subprocess
import tempfile
import unittest
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target/release/zefra"


@contextmanager
def panel(path, token=None):
    env = {**os.environ, "ZEFRA_DB_PATH": str(path)}
    env.pop("ZEFRA_WORKSPACE_TOKEN", None)
    if token:
        env["ZEFRA_WORKSPACE_TOKEN"] = token
    with subprocess.Popen([BINARY, "serve", "0"], env=env, stderr=subprocess.PIPE, text=True) as proc:
        try:
            base = proc.stderr.readline().strip().removeprefix("Zefra ")
            if not base.startswith("http://127.0.0.1:"):
                raise AssertionError(base)
            yield base
        finally:
            proc.terminate()


def workspace(base, change=None, token=None, path="/workspace"):
    headers = {"Origin": base, "Content-Type": "application/json"}
    if token:
        headers["Authorization"] = "Basic " + base64.b64encode(f"zefra:{token}".encode()).decode()
    body = None if change is None else json.dumps(change).encode()
    req = urllib.request.Request(base + path, data=body, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=5) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        with error:
            return error.code, error.read()


class WorkspaceDatabase(unittest.TestCase):
    def test_save_conflict_and_restart(self):
        binding = {"node": "edge-01", "host": "edge.test", "user": "ops", "port": 22,
                   "auth": "password", "checkedAt": 100, "fingerprint": "SHA256:" + "A" * 43,
                   "machine": {"hostname": "edge", "arch": "aarch64", "platform": "linux",
                               "version": "0.1.0", "cores": ["shoes"]}}
        report = {"schema": "zefra.node-observation/v1", "node": "edge-01", "driver": "shoes",
                  "observed_at": 100, "desired_sha256": "0" * 64, "disk_sha256": None, "listeners": []}
        doc = {"manifest": (ROOT / "examples/fleet.yaml").read_text(), "reports": [report],
               "machines": [binding], "filename": "fleet.yaml", "source": "test", "edited": False}
        with tempfile.TemporaryDirectory() as folder:
            db = Path(folder) / "data/panel.sqlite3"
            with panel(db) as base:
                self.assertEqual(workspace(base), (200, {"revision": 0, "workspace": None}))
                preview_route = "/workspace/restore-preview"
                status, plan = workspace(base, doc, path=preview_route)
                self.assertEqual(status, 200)
                self.assertTrue(all(node["status"] == "added" for node in plan["nodes"]))
                self.assertEqual((plan["revision"], plan["current_reports"], plan["current_machines"]), (0, 0, []))
                self.assertIsNone(workspace(base)[1]["workspace"])
                first = {"revision": plan["revision"], "workspace": doc}
                self.assertEqual(workspace(base, first), (200, 1))
                self.assertEqual(workspace(base, first)[0], 409)
                status, plan = workspace(base, {**doc, "machines": []}, path=preview_route)
                self.assertEqual(status, 200)
                self.assertEqual((plan["revision"], plan["current_machines"], plan["current_reports"]),
                                 (1, [binding], 1))
                self.assertEqual(workspace(base, {**doc, "machines": [binding, binding]}, path=preview_route)[0], 400)
                second = {"revision": 1, "workspace": {**doc, "edited": True}}
                with ThreadPoolExecutor(2) as pool:
                    statuses = list(pool.map(lambda _: workspace(base, second)[0], range(2)))
                self.assertCountEqual(statuses, [200, 409])
                for key in ("password", "token", "privateKey"):
                    doc["machines"] = [{**binding, key: "secret-field-marker"}]
                    self.assertEqual(workspace(base, {"revision": 2, "workspace": doc})[0], 422)
                doc["machines"] = [{**binding, "node": "unknown"}]
                self.assertEqual(workspace(base, {"revision": 2, "workspace": doc})[0], 400)
            self.assertEqual(db.stat().st_mode & 0o777, 0o600)
            self.assertNotIn(b"secret-field-marker", db.read_bytes())
            token = secrets.token_urlsafe()
            with panel(db, token) as base:
                self.assertEqual(workspace(base)[0], 401)
                self.assertEqual(workspace(base, first)[0], 401)
                self.assertEqual(workspace(base, doc, path=preview_route)[0], 401)
                self.assertEqual(workspace(base, token=token), (200, {
                    "revision": 2, "workspace": {**doc, "edited": True, "machines": [binding]}}))


if __name__ == "__main__":
    unittest.main()
