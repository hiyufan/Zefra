"""Build both registry packages from the same two GitHub Release executables."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
TEMPLATE = ROOT / "packaging/npm"
MACHINES = {"x86_64": 62, "aarch64": 183}


def pack(binaries, output):
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        package = Path(tmp) / "package"
        shutil.copytree(TEMPLATE, package)
        native = package / "native"
        native.mkdir()
        for arch, machine in MACHINES.items():
            binary = binaries / f"zefra-linux-{arch}"
            with binary.open("rb") as stream:
                header = stream.read(20)
            if header[:6] != b"\x7fELF\x02\x01" or int.from_bytes(header[18:20], "little") != machine:
                raise ValueError(f"Expected a Linux {arch} ELF binary: {binary}")
            dest = native / binary.name
            shutil.copyfile(binary, dest)
            dest.chmod(0o755)
        manifest = package / "package.json"
        metadata = json.loads(manifest.read_text())
        del metadata["private"]
        for name, registry in [("zefra", "https://registry.npmjs.org"),
                               ("@hiyufan/zefra", "https://npm.pkg.github.com")]:
            metadata.update(name=name, version=version, publishConfig={"registry": registry})
            manifest.write_text(json.dumps(metadata, indent=2) + "\n")
            subprocess.run(["npm", "pack", "--ignore-scripts", "--pack-destination", output],
                           cwd=package, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    pack(args.binaries.resolve(), args.output.resolve())
