"""Exercise mixed GNU and Rust static links and binary transformations on Linux."""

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
    return subprocess.check_output([BIN / tool if rust else tool, *args], env=ENV)


def execute(image):
    subprocess.run([*RUNNER, image], check=True)


def expect_error(work, message, *args):
    missing = work / "must-not-exist"
    result = subprocess.run([BIN / "ld", "-o", missing, *args], env=ENV, capture_output=True)
    assert result.returncode != 0 and message in result.stderr, result.stderr
    assert not missing.exists()


def sections(path):
    output = run("readelf", "-WS", path).decode()
    return {
        name: (int(address, 16), int(size, 16))
        for name, address, size in re.findall(
            r"\[\s*\d+\]\s+(\.\S+)\s+\S+\s+([0-9a-f]+)\s+[0-9a-f]+\s+([0-9a-f]+)",
            output,
        )
    }


with tempfile.TemporaryDirectory() as directory:
    work = Path(directory)
    start = ROOT / "reference/start.o"
    archive = ROOT / "reference/libstatus.a"
    rust_start = work / "rust-start.o"
    rust_status = work / "rust-status.o"
    rust_archive = work / "librust.a"
    run("as", "-o", rust_start, ROOT / "source/start.s", rust=True)
    run("as", "-o", rust_status, ROOT / "source/status.s", rust=True)
    run("ar", "rcsD", rust_archive, rust_status, rust=True)

    script = work / "layout.ld"
    script.write_text("""ENTRY(_start)
SECTIONS {
    . = 0x401000;
    .text : { *(.text .text.*) }
    .rodata ALIGN(4096) : { *(.rodata) }
    .data ALIGN(4096) : { *(.data) }
    .bss ALIGN(16) : { *(.bss) }
    /DISCARD/ : { *(.note.GNU-stack) }
}
""")
    gnu_linked = work / "gnu-linked"
    rust_linked = work / "rust-linked"
    run("ld", "-T", script, "-o", gnu_linked, rust_start, rust_archive)
    run("ld", "-static", "-m", "elf_x86_64", "-T", script, "-o", rust_linked, start, archive, rust=True)
    for image in (gnu_linked, rust_linked):
        execute(image)
        assert b"0x401000" in run("readelf", "-Wh", image)
        expected = {".text": (0x401000, 17), ".rodata": (0x402000, 1), ".data": (0x403000, 4), ".bss": (0x403010, 8)}
        assert expected.items() <= sections(image).items(), sections(image)
        program_headers = run("readelf", "-Wl", image)
        assert b"LOAD" in program_headers
        for only in ((), ("-j", ".text"), ("-R", ".rodata")):
            gnu_flat = work / "gnu.bin"
            rust_flat = work / "rust.bin"
            run("objcopy", "-O", "binary", *only, image, gnu_flat)
            run("objcopy", "-O", "binary", *only, image, rust_flat, rust=True)
            assert gnu_flat.read_bytes() == rust_flat.read_bytes(), (image, only)
    assert run("nm", "-g", gnu_linked) == run("nm", "-g", rust_linked)

    # Debug stripping keeps the startup relocation and symbol table for another link.
    debug = work / "debug.o"
    stripped = work / "stripped.o"
    run("as", "--64", "-g", "-o", debug, ROOT / "source/start.s")
    assert b".debug_line" in run("readelf", "-WS", debug)
    run("strip", "-g", "-o", stripped, debug, rust=True)
    assert b".debug_line" not in run("readelf", "-WS", stripped)
    assert b"R_X86_64_PLT32" in run("readelf", "-Wr", stripped)
    selected = work / "selected.o"
    run("objcopy", "-j", ".text", "-j", ".note.GNU-stack", stripped, selected, rust=True)
    assert ".data" not in sections(selected)
    before = work / "selected-run"
    run("ld", "-o", before, selected, archive)
    execute(before)

    # Both ELF variants remain runnable after the Rust tool strips their symbols.
    for image in (gnu_linked, rust_linked):
        run("strip", "--strip-all", image, rust=True)
        assert ".symtab" not in sections(image)
        execute(image)

    second = work / "second.o"
    run("ld", "-o", second, rust_start, archive, rust=True)
    execute(second)

    # An archive is rescanned for transitive references, including earlier members.
    bridge_source = work / "bridge.s"
    bridge = work / "bridge.o"
    bridge_source.write_text(".intel_syntax noprefix\n.globl exit_status\nexit_status: jmp last\n")
    tail_source = work / "tail.s"
    tail = work / "tail.o"
    tail_source.write_text(".intel_syntax noprefix\n.globl last\nlast: xor eax,eax\nret\n")
    run("as", "-o", bridge, bridge_source, rust=True)
    run("as", "-o", tail, tail_source, rust=True)
    transitive = work / "libtransitive.a"
    run("ar", "rcsD", transitive, tail, bridge, rust=True)
    run("ld", "-o", second, start, transitive, rust=True)
    execute(second)

    # Exercise a COMMON allocation and Linux zero-fill in a writable segment.
    memory_source = work / "memory.s"
    memory_object = work / "memory.o"
    memory_source.write_text(""".intel_syntax noprefix
.globl _start
.weak absent
.comm workspace,8,8
.text
_start:
    mov rdi, qword ptr [rip + workspace]
    movabs rax, OFFSET FLAT:absent
    or rdi, rax
    mov qword ptr [rip + workspace], rdi
    mov eax, 60
    syscall
.section .note.GNU-stack,"",@progbits
""")
    run("as", "--64", "-o", memory_object, memory_source)
    run("ld", "-o", second, memory_object, rust=True)
    execute(second)

    expect_error(work, b"undefined reference to exit_status", start)
    expect_error(work, b"duplicate definition of _start", start, rust_start)
    distant_script = work / "distant.ld"
    distant_script.write_text("SECTIONS { . = 0x401000; .text : { *(.text) } }")
    overflow_source = work / "overflow.s"
    overflow = work / "overflow.o"
    overflow_source.write_text(".intel_syntax noprefix\n.globl _start\n_start:\n.byte target\n.data\ntarget: .long 0\n")
    run("as", "-o", overflow, overflow_source)
    expect_error(work, b"relocation 14 overflow", "-T", distant_script, overflow)

print("GNU and Rust static outputs interoperate, and stripped executables still run.")
