"""Exercise the Linux installation entry point, readiness signal and data retention."""
import os
from pathlib import Path
import pty
import socket
import subprocess
import tempfile
import unittest
import urllib.request

from workspace_db import BINARY


class PanelCli(unittest.TestCase):
    def test_first_install_and_uninstall(self):
        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder)
            data = home / ".local/share/zefra"
            exe = data / "bin/zefra"
            db = data / "panel.sqlite3"
            # A developer's own systemd user session must never participate.
            systemctl = home / "systemctl"
            systemctl.write_text("#!/bin/sh\nexit 1\n")
            systemctl.chmod(0o755)
            env = {"PATH": f"{home}:{os.defpath}", "HOME": folder, "LANG": "C.UTF-8"}

            def cli(*args, stdin=subprocess.DEVNULL, check=True):
                return subprocess.run([BINARY, *args], env=env, stdin=stdin, check=check,
                                      capture_output=True, text=True, timeout=10)

            self.assertIn("尚未安装", cli().stdout)
            self.assertFalse(exe.exists())
            master, slave = pty.openpty()
            try:
                os.write(master, b"none\nn\n")
                result = cli(stdin=slave)
            finally:
                os.close(master)
                os.close(slave)
            self.assertIn("选装内核 [shoes]", result.stderr)
            self.assertIn("在前台运行", result.stderr)
            self.assertIn(str(exe), cli().stdout)
            self.assertFalse(db.exists())

            with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as notify:
                notify.bind(str(home / "notify"))
                notify.settimeout(5)
                service_env = {**env, "NOTIFY_SOCKET": str(home / "notify"), "ZEFRA_PANEL_SERVICE": "1"}
                with subprocess.Popen([exe, "serve", "0"], env=service_env, stderr=subprocess.PIPE,
                                      text=True) as server:
                    try:
                        message = notify.recv(4096).decode()
                        base = server.stderr.readline().strip().removeprefix("Zefra ")
                        self.assertTrue(message.startswith(f"READY=1\nSTATUS={base} · Zefra "))
                        self.assertIn(f"程序 {exe} · 数据库 {db}", message)
                        with urllib.request.urlopen(base, timeout=3) as response:
                            self.assertIn(b'id="onboarding"', response.read())
                        port = base.rsplit(":", 1)[1]
                        conflict = subprocess.run([exe, "serve", port], env=service_env,
                                                  capture_output=True, timeout=5)
                        self.assertNotEqual(conflict.returncode, 0)
                        notify.setblocking(False)
                        with self.assertRaises(BlockingIOError):
                            notify.recv(4096)
                    finally:
                        server.terminate()

            self.assertNotEqual(cli("uninstall", check=False).returncode, 0)
            self.assertTrue(exe.exists())
            cli("uninstall", "--yes")
            self.assertFalse(exe.exists())
            self.assertTrue(db.exists())
            cli("install", "--cores", "none")
            (data / "services").mkdir()
            cli("uninstall", "--yes")
            self.assertTrue(exe.exists())


if __name__ == "__main__":
    unittest.main()
