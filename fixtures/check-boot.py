"""Build a freestanding fixture with the Rust tools and run it under QEMU/OVMF."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT.parent / "target/debug"
FIRMWARE = Path(os.environ.get("OVMF_DIR", "/usr/share/OVMF"))
CHECKPOINT = "OSCRAFT_BINUTILS_BOOT\n"

with tempfile.TemporaryDirectory() as directory:
    work = Path(directory)
    efi = work / "esp/EFI/BOOT"
    efi.mkdir(parents=True)

    for source in ("entry", "checkpoint"):
        subprocess.run([BIN / "as", "-o", f"{source}.o", ROOT / "boot" / f"{source}.s"], cwd=work, check=True)
    for tool, args in (
        ("ar", ["rcsD", "libcheckpoint.a", "checkpoint.o"]),
        ("ld", ["-T", ROOT / "boot/kernel.ld", "-o", "kernel.elf", "entry.o", "libcheckpoint.a"]),
        ("strip", ["-s", "kernel.elf"]),
        ("objcopy", ["-O", "binary", "-j", ".text", "-j", ".rodata", "kernel.elf", "kernel.bin"]),
    ):
        subprocess.run([BIN / tool, *args], cwd=work, check=True)

    subprocess.run(["clang", "--target=x86_64-pc-windows-msvc", "-c", ROOT / "boot/efi-shim.s", "-o", "shim.obj"], cwd=work, check=True)
    subprocess.run([
        "lld-link", "/subsystem:efi_application", "/entry:efi_main", "/nodefaultlib",
        "/fixed:no", "/opt:noref", f"/out:{efi / 'BOOTX64.EFI'}", "shim.obj",
    ], cwd=work, check=True)

    variables = work / "OVMF_VARS.fd"
    shutil.copyfile(FIRMWARE / "OVMF_VARS_4M.fd", variables)
    log = work / "debug.log"
    qemu = [
        "qemu-system-x86_64", "-machine", "q35,accel=tcg", "-m", "256M",
        "-drive", f"if=pflash,format=raw,readonly=on,file={FIRMWARE / 'OVMF_CODE_4M.fd'}",
        "-drive", f"if=pflash,format=raw,file={variables}",
        "-drive", "format=raw,file=fat:rw:esp",
        "-display", "none", "-serial", "none", "-monitor", "none", "-net", "none",
        "-device", "isa-debug-exit,iobase=0xf4,iosize=4",
        "-debugcon", f"file:{log}", "-no-reboot", "-no-shutdown",
    ]
    try:
        result = subprocess.run(qemu, cwd=work, timeout=90)
    except subprocess.TimeoutExpired as error:
        raise SystemExit(f"OVMF boot timed out. Debug console output: {log.read_text() if log.exists() else ''}") from error
    console = log.read_text() if log.exists() else ""
    if result.returncode != 33 or CHECKPOINT not in console:
        raise SystemExit(f"Unexpected QEMU exit {result.returncode}. Debug console output: {console}")
    print(CHECKPOINT, end="")
