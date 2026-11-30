"""Run in private mount and network namespaces (see README)."""
import contextlib
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from native_smoke import CORES, ZEFRA

EXAMPLE = ZEFRA.parents[2] / "examples/chain.yaml"


def main():
    subprocess.run(["mount", "--make-rprivate", "/"], check=True)
    subprocess.run(["mount", "-t", "tmpfs", "tmpfs", "/run"], check=True)
    nodes = {"entry": "shoes", "relay": "sing-box", "exit": "xray"}
    def ip(*args):
        subprocess.run(["ip", *args], check=True)

    for node in nodes:
        ip("netns", "add", node)
        ip("-n", node, "link", "set", "lo", "up")
    for subnet, (left, right) in enumerate([("entry", "relay"), ("relay", "exit")], 1):
        ip("link", "add", "vnext", "netns", left, "type", "veth", "peer", "name", "vprev", "netns", right)
        for n, (node, iface) in enumerate([(left, "vnext"), (right, "vprev")], 1):
            ip("-n", node, "addr", "add", f"10.74.{subnet}.{n}/30", "dev", iface)
            ip("-n", node, "link", "set", iface, "up")

    with tempfile.TemporaryDirectory() as tmp, contextlib.ExitStack() as cleanup:
        root = Path(tmp)
        (root / "proof").write_text("reachable-only-on-exit")
        def start(node, *args):
            process = subprocess.Popen(["ip", "netns", "exec", node, *args],
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            cleanup.callback(process.wait, 5)
            cleanup.callback(process.terminate)
            return process

        start("exit", sys.executable, "-m", "http.server", "28080", "--bind", "127.0.0.1", "--directory", tmp)
        for node, core in reversed(nodes.items()):
            _, args, filename = CORES[core]
            config = root / filename
            subprocess.run([ZEFRA, "stage", EXAMPLE, node, config], check=True)
            process = start(node, core, *args, config)
            if node == "relay":
                relay = process

        def request():
            return subprocess.run(["ip", "netns", "exec", "entry", "curl", "-fsS", "--max-time", "2",
                                   "--noproxy", "", "--proxytunnel", "--proxy", "http://127.0.0.1:18080",
                                   "http://127.0.0.1:28080/proof"], capture_output=True)
        deadline = time.monotonic() + 7
        while request().stdout != b"reachable-only-on-exit":
            if time.monotonic() >= deadline:
                raise AssertionError("request did not reach exit")
            time.sleep(.1)
        relay.terminate()
        relay.wait(5)
        assert request().returncode != 0, "entry bypassed stopped relay"
        print("PASS entry → relay → exit, stopped relay breaks forwarding")


if __name__ == "__main__":
    # Never mount over the host's /run. The test owns its private namespaces.
    import os
    for namespace in ("mnt", "net"):
        if os.stat(f"/proc/self/ns/{namespace}").st_ino == os.stat(f"/proc/1/ns/{namespace}").st_ino:
            sys.exit("Launch in new mount and network namespaces as documented.")
    main()
