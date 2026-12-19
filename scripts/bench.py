"""Measure release CLI wall time, child peak RSS, throughput, and output bytes."""

import argparse
import json
import os
from pathlib import Path
import platform
from statistics import median
import subprocess
import tempfile
from time import perf_counter_ns

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "fixtures/reference"


def sample(argv, stdout):
    start = perf_counter_ns()
    with stdout.open("wb") as capture:
        with subprocess.Popen(argv, stdout=capture) as process:
            _, status, usage = os.wait4(process.pid, 0)
            process.returncode = os.waitstatus_to_exitcode(status)
    seconds = (perf_counter_ns() - start) / 1_000_000_000
    if process.returncode:
        raise subprocess.CalledProcessError(process.returncode, argv)
    rss_bytes = usage.ru_maxrss if platform.system() == "Darwin" else 1024 * usage.ru_maxrss
    return seconds, rss_bytes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--warmups", type=int, default=2)
    parser.add_argument("--iterations", type=int, default=5)
    args = parser.parse_args()
    if args.iterations < 1 or args.warmups < 0:
        parser.error("expected at least one iteration and zero or more warmups")

    binaries = args.bin_dir.resolve()
    with tempfile.TemporaryDirectory() as temporary:
        work = Path(temporary)
        stdout = work / "stdout"
        archive = work / "libmany.a"
        executable = work / "app.elf"
        binary = work / "app.bin"
        start = FIXTURES / "start.o"
        status = FIXTURES / "status.o"
        library = FIXTURES / "libstatus.a"
        subprocess.run([binaries / "ar", "qcS", archive, *([status] * 256)], check=True)
        subprocess.run([binaries / "ld", "-o", executable, start, library], check=True)
        workloads = [
            ("startup", "oscraft-binutils", ["--version"], 0, stdout),
            ("inspect-elf", "readelf", ["-a", *([start] * 256)], 256 * start.stat().st_size, stdout),
            ("list-archive", "ar", ["t", archive], archive.stat().st_size, stdout),
            ("static-link", "ld", ["-o", executable, start, library], start.stat().st_size + library.stat().st_size, executable),
            ("export-image", "objcopy", ["-O", "binary", executable, binary], executable.stat().st_size, binary),
        ]
        results = []
        for name, tool, flags, input_bytes, output in workloads:
            argv = [binaries / tool, *flags]
            for _ in range(args.warmups):
                sample(argv, stdout)
            samples = [sample(argv, stdout) for _ in range(args.iterations)]
            wall = median(seconds for seconds, _ in samples)
            results.append({
                "workload": name,
                "wall_ms_median": round(wall * 1000, 3),
                "input_bytes": input_bytes,
                "input_mib_per_second": round(input_bytes / (1024 * 1024 * wall), 3) if input_bytes else None,
                "peak_rss_bytes_max": max(rss for _, rss in samples),
                "output_bytes": output.stat().st_size,
            })
        print(json.dumps({
            "host": platform.platform(),
            "version": subprocess.check_output([binaries / "oscraft-binutils", "--version"], text=True).strip(),
            "iterations": args.iterations,
            "warmups": args.warmups,
            "results": results,
        }, indent=2))


if __name__ == "__main__":
    main()
