"""Verify Rust object and archive production with the GNU Binutils toolchain."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target/debug"
ENV = {**os.environ, "LC_ALL": "C"}


def run(tool, *args, cwd, rust=False):
    executable = BIN / tool if rust else tool
    return subprocess.check_output([executable, *args], cwd=cwd, env=ENV)


def relocations(path, cwd):
    records = []
    for line in run("readelf", "-Wr", path, cwd=cwd).decode().splitlines():
        if line.startswith("Relocation section"):
            records.append(line.split("'")[1])
        fields = line.split()
        if len(fields) >= 5 and fields[2].startswith("R_X86_64_"):
            records.append((fields[0], *fields[2:]))
    return records


with tempfile.TemporaryDirectory() as directory:
    work = Path(directory)
    rust_dir = work / "rust"
    gnu_dir = work / "gnu"
    rust_dir.mkdir()
    gnu_dir.mkdir()
    cases = {
        "start": (".text",),
        "status": (".text", ".data", ".rodata"),
        "bootstrap": (".text", ".rodata"),
    }
    for stem, sections in cases.items():
        source = ROOT / "fixtures/source" / f"{stem}.s"
        rust_object = rust_dir / f"{stem}.o"
        gnu_object = gnu_dir / f"{stem}.o"
        run("as", "--64", "-o", rust_object, source, cwd=work, rust=True)
        run("as", "--64", "-o", gnu_object, source, cwd=work)
        assert relocations(rust_object, work) == relocations(gnu_object, work), stem
        assert run("size", rust_object, cwd=work).splitlines()[1].split()[:5] == (
            run("size", gnu_object, cwd=work).splitlines()[1].split()[:5]
        ), stem
        for section in sections:
            for path in (rust_object, gnu_object):
                run("objcopy", "-O", "binary", "-j", section, path, path.with_suffix(".bin"), cwd=work)
            assert rust_object.with_suffix(".bin").read_bytes() == gnu_object.with_suffix(".bin").read_bytes(), (stem, section)

    # GNU consumes Rust ELF objects and GNU-format archive symbol indexes.
    member = rust_dir / "long member name for archive.o"
    member.write_bytes((rust_dir / "status.o").read_bytes())
    rust_archive = work / "librust.a"
    run("ar", "rcsD", rust_archive, member, cwd=work, rust=True)
    baseline = rust_archive.read_bytes()
    assert run("ar", "t", rust_archive, cwd=work).splitlines() == [member.name.encode()]
    assert b"exit_status in " + member.name.encode() in run("nm", "-s", rust_archive, cwd=work)
    run("ranlib", "-D", rust_archive, cwd=work, rust=True)
    assert rust_archive.read_bytes() == baseline
    run("ar", "rcsD", rust_archive, member, cwd=work, rust=True)
    assert rust_archive.read_bytes() == baseline

    # Rust reads, extracts, updates, and indexes an archive created by GNU.
    gnu_member = gnu_dir / member.name
    gnu_member.write_bytes((gnu_dir / "status.o").read_bytes())
    gnu_archive = work / "libgnu.a"
    run("ar", "rcSD", gnu_archive, gnu_member, cwd=work)
    assert run("ar", "t", gnu_archive, cwd=work, rust=True).splitlines() == [member.name.encode()]
    run("ar", "x", gnu_archive, cwd=work, rust=True)
    assert (work / member.name).read_bytes() == gnu_member.read_bytes()
    run("ar", "r", gnu_archive, member, cwd=work, rust=True)
    assert run("ar", "p", gnu_archive, member.name, cwd=work) == member.read_bytes()
    note = work / "note.txt"
    note.write_bytes(b"odd")
    run("ar", "q", gnu_archive, note, cwd=work, rust=True)
    assert run("ar", "p", gnu_archive, note.name, cwd=work) == b"odd"
    run("ar", "d", gnu_archive, note.name, cwd=work, rust=True)
    run("ranlib", gnu_archive, cwd=work, rust=True)
    assert run("ar", "t", gnu_archive, cwd=work).splitlines() == [member.name.encode()]
    assert b"exit_status in " + member.name.encode() in run("nm", "-s", gnu_archive, cwd=work)

    # GNU's linker resolves the archive member, then the resulting program runs.
    for index, (start, archive) in enumerate(
        ((gnu_dir / "start.o", rust_archive), (rust_dir / "start.o", gnu_archive))
    ):
        program = work / f"linked-{index}"
        run("ld", "-m", "elf_x86_64", "-static", "-e", "_start", "-o", program, start, archive, cwd=work)
        subprocess.run([program], cwd=work, check=True)

print("GNU and Rust agree on instruction bytes and relocations. GNU linked and ran both mixed pipelines.")
