"""Differential tests for Milestone 4 using the native GNU toolchain."""

import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT.parent / "target/debug"
ENV = {**os.environ, "LC_ALL": "C"}
RUNNER = shlex.split(os.environ.get("OSCRAFT_TEST_RUNNER", ""))


def run(tool, *args, rust=False):
    return subprocess.check_output([BIN / tool if rust else tool, *args], env=ENV).decode()


def instructions(output):
    rows = []
    for line in output.splitlines():
        match = re.match(r"\s*([0-9a-f]+):\s+((?:[0-9a-f]{2}[ \t]+)+)\s*([a-z0-9]+)", line)
        if match:
            rows.append((match[1], bytes.fromhex(match[2]), match[3]))
    return rows


def address(path, symbol):
    for line in run("nm", path).splitlines():
        fields = line.split()
        if fields[-1] == symbol and len(fields) == 3:
            return int(fields[0], 16)
    raise AssertionError(f"symbol missing: {symbol}")


with tempfile.TemporaryDirectory() as directory:
    work = Path(directory)
    for source in ("start", "status", "bootstrap"):
        obj = work / f"{source}.o"
        run("as", "-o", obj, ROOT / "source" / f"{source}.s", rust=True)
        gnu = instructions(run("objdump", "-dw", "-M", "intel", obj))
        rust = instructions(run("objdump", "-d", "-M", "intel", obj, rust=True))
        assert gnu and gnu == rust, (source, gnu, rust)

    # Compare new assembler forms without branch relaxation (external target).
    extended = work / "extended.s"
    extended.write_text(".intel_syntax noprefix\nendbr64\nint3\nlodsb\nout dx,al\nout dx,eax\njbe target\njno target\n")
    for rust in (False, True):
        obj = work / f"extended-{rust}.o"
        run("as", "-o", obj, extended, rust=rust)
        run("objcopy", "-O", "binary", "-j", ".text", obj, obj.with_suffix(".bin"))
    assert (work / "extended-False.bin").read_bytes() == (work / "extended-True.bin").read_bytes()

    # GNU-produced DWARF can be read from GNU and Rust linked images.
    source = work / "lines.c"
    source.write_text("int probe(int x) {\n    return x + 17;\n}\n")
    for version in (2, 3, 4, 5):
        obj = work / f"lines-{version}.o"
        run("cc", "-O0", "-g", f"-gdwarf-{version}", "-ffreestanding", "-fno-pie", "-c", source, "-o", obj)
        for linker in (False, True):
            image = work / f"debug-{version}-{linker}"
            run("ld", "-e", "probe", "-o", image, obj, rust=linker)
            pc = address(image, "probe")
            args = ["-fs", "-e", image, f"{pc:x}", f"{pc + 1:x}", "0"]
            expected = run("addr2line", *args)
            assert "lines.c:1" in expected, expected
            assert run("addr2line", *args, rust=True) == expected
            assert "lines.c:1" in run("readelf", "--debug-dump=decodedline", image, rust=True)

    mangled = work / "mangled.s"
    mangled.write_text(".globl _ZN3foo3barEi\n.type _ZN3foo3barEi,@function\n_ZN3foo3barEi: ret\n.size _ZN3foo3barEi, . - _ZN3foo3barEi\n")
    obj = work / "mangled.o"
    run("as", "-o", obj, mangled, rust=True)
    assert run("nm", "-CS", obj, rust=True) == run("nm", "-CS", obj)
    assert "foo::bar(int)" in run("nm", "-C", obj, rust=True)

    shared = work / "mangled.so"
    run("ld", "-shared", "-o", shared, obj)
    assert run("nm", "-DC", shared, rust=True) == run("nm", "-DC", shared)

    common = work / "common.o"
    common_source = work / "common.s"
    common_source.write_text(".comm shared,8,8\n")
    run("as", "-o", common, common_source)
    expected = None
    for rust in (False, True):
        combined = work / "common-combined.o"
        run("ld", "-r", "-o", combined, common, rust=rust)
        symbols = run("nm", combined)
        if expected is None:
            expected = symbols
        assert symbols == expected and " C shared" in symbols

    start = work / "start.o"
    status = work / "status.o"
    for partial_linker in (False, True):
        partial = work / "partial.o"
        run("ld", "-r", "-o", partial, start, status, rust=partial_linker)
        assert ".rela.text" in run("readelf", "-Wr", partial)
        for final_linker in (False, True):
            image = work / "linked"
            run("ld", "-o", image, partial, rust=final_linker)
            subprocess.run([*RUNNER, image], check=True)
    partial = work / "undefined.o"
    run("ld", "-r", "-o", partial, start, rust=True)
    assert b"exit_status" in subprocess.check_output(["nm", "-u", partial])
    archive = work / "libstatus.a"
    run("ar", "rcsD", archive, status)
    image = work / "library-link"
    run("ld", "-o", image, partial, f"-L{work}", "-lstatus", rust=True)
    subprocess.run([*RUNNER, image], check=True)

    source = work / "gc.s"
    source.write_text(""".intel_syntax noprefix
.section .text.entry,"ax",@progbits
.globl _start
_start: call live
mov edi,eax
mov eax,60
syscall
.section .text.live,"ax",@progbits
.globl live
live: xor eax,eax
ret
.section .text.dead,"ax",@progbits
.globl dead
dead: call never_defined
ret
.section .text.keep,"ax",@progbits
.globl kept
kept: ret
.section .text.forced,"ax",@progbits
.globl forced
forced: ret
.section .text.retained,"axR",@progbits
.globl retained
retained: ret
.section .note.GNU-stack,"",@progbits
""")
    script = work / "gc.ld"
    script.write_text("ENTRY(_start) SECTIONS { . = 0x401000; .text : { KEEP(*(.text.keep)) *(.text.*) } }")
    obj = work / "gc.o"
    run("as", "-o", obj, source)
    raw = obj
    obj = work / "gc-partial.o"
    run("ld", "-r", "-o", obj, raw, rust=True)
    for linker in (False, True):
        image = work / "gc"
        run("ld", "--gc-sections", "-u", "forced", "-T", script, "-o", image, obj, rust=linker)
        names = {line.split()[-1] for line in run("nm", image).splitlines()}
        assert names == {"_start", "live", "kept", "forced", "retained"}, names
        subprocess.run([*RUNNER, image], check=True)

print("GNU disassembly, DWARF, demangling, and linker compatibility checks passed.")
