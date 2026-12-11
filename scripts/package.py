"""Package native release binaries with stable archive metadata."""

import argparse
import gzip
import io
import json
from pathlib import Path
import subprocess
import tarfile

ROOT = Path(__file__).resolve().parent.parent


def package_info():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=ROOT
    ))
    return next(package for package in metadata["packages"] if package["name"] == "oscraft-binutils")


def add(archive, filename, data, mode):
    entry = tarfile.TarInfo(filename)
    entry.mode = mode
    entry.size = len(data)
    archive.addfile(entry, io.BytesIO(data))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True, choices=["x86_64-unknown-linux-gnu"])
    parser.add_argument("--bin-dir", required=True, type=Path)
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    args = parser.parse_args()

    package = package_info()
    binaries = sorted(target["name"] for target in package["targets"] if target["kind"] == ["bin"])
    prefix = f"oscraft-binutils-{package['version']}-{args.target}"
    args.output.mkdir(parents=True, exist_ok=True)
    destination = args.output / f"{prefix}.tar.gz"
    # Read and validate the build before creating the archive.
    inputs = [(f"bin/{name}", (args.bin_dir / name).read_bytes(), 0o755) for name in binaries]
    inputs.append(("install.sh", (ROOT / "install.sh").read_bytes(), 0o755))
    inputs += [(name, (ROOT / name).read_bytes(), 0o644) for name in ("README.md", "CHANGELOG.md")]
    with destination.open("wb") as file, gzip.GzipFile(filename="", fileobj=file, mode="wb", mtime=0) as compressed:
        with tarfile.open(fileobj=compressed, mode="w|", format=tarfile.USTAR_FORMAT) as archive:
            for filename, data, mode in inputs:
                add(archive, f"{prefix}/{filename}", data, mode)
    print(destination)


if __name__ == "__main__":
    main()
