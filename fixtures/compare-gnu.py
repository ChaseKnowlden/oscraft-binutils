"""Compare the supported inspection output with GNU Binutils in the C locale."""

import difflib
import os
from pathlib import Path
import re
import subprocess
import sys


ROOT = Path(__file__).resolve().parent.parent
BIN = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target/debug"
FILES = ["fixtures/reference/" + name for name in ("start.o", "status.o", "static-executable")]


def output(tool, *args, gnu=False):
    executable = tool if gnu else BIN / tool
    return subprocess.check_output(
        [executable, *args],
        cwd=ROOT,
        env={**os.environ, "LC_ALL": "C"},
        text=True,
    )


def compare(tool, options, file, normalize, gnu_options=None):
    expected = normalize(output(tool, *(gnu_options or options), file, gnu=True), True)
    actual = normalize(output(tool, *options, file), False)
    if actual != expected:
        diff = difflib.unified_diff(
            str(expected).splitlines() if isinstance(expected, str) else list(map(str, expected)),
            str(actual).splitlines() if isinstance(actual, str) else list(map(str, actual)),
            fromfile="GNU", tofile="Rust", lineterm="",
        )
        raise SystemExit(f"{tool} {' '.join(options)} {file}\n" + "\n".join(diff))


def header(text, _gnu):
    fields = re.findall(
        r"^\s+(Type|Entry point address|Start of program headers|Start of section headers|"
        r"Flags|Number of program headers|Number of section headers|"
        r"Section header string table index):\s*(\S+)",
        text,
        re.M,
    )
    assert len(fields) == 8
    return fields


def sections(text, gnu):
    flags = {"W": 1, "A": 2, "X": 4, "M": 16, "S": 32, "I": 64, "L": 128}
    records = []
    for index, record in re.findall(r"^\s*\[\s*(\d+)\]\s+(.+)$", text, re.M):
        fields = record.split()
        if index == "0":
            fields.insert(0, "")
        name, kind, address, offset, size, width, *rest = fields
        flag = rest[0] if len(rest) == 4 else ""
        mask = sum(flags[letter] for letter in flag) if gnu else int(flag, 16)
        records.append((index, name, kind, address, offset, size, width, mask, *rest[-3:]))
    assert records
    return records


def programs(text, gnu):
    records = []
    for kind, record in re.findall(r"^\s*(\w+)\s+(0x[0-9a-f]+ .+)$", text, re.M):
        fields = record.split()
        if len(fields) < 7:
            continue
        *numbers, alignment = fields[:5] + fields[-1:]
        permissions = "".join(fields[5:-1])
        flags = sum({"R": 4, "W": 2, "E": 1}[flag] for flag in permissions) if gnu else int(permissions, 16)
        records.append((kind, *[int(value, 16) for value in numbers], flags, int(alignment, 16)))
    return records


def symbols(text, _gnu):
    return [tuple(line.split()) for line in text.splitlines() if re.match(r"^\s*\d+:", line)]


def relocations(text, gnu):
    records = []
    for line in text.splitlines():
        if not re.match(r"^\s*[0-9a-f]{16}\s", line):
            continue
        *record, addend = line.split()
        if gnu:
            addend = int(record.pop() + addend, 16)
        else:
            addend = int(addend)
        records.append((*record, addend))
    return records


def objdump_header(text, _gnu):
    return re.findall(r"(file format \S+|architecture: [\w:-]+|start address 0x[0-9a-f]+)", text)


def objdump_sections(text, gnu):
    records = []
    for index, section, size, address, rest in re.findall(
        r"^\s*(\d+)\s+(\S+)\s+([0-9a-f]+)\s+([0-9a-f]+)\s+(.+)$", text, re.M
    ):
        offset, align = rest.split()[-2:]
        alignment = 2 ** int(align.removeprefix("2**")) if gnu else int(align)
        records.append((index, section, int(size, 16), int(address, 16), int(offset, 16), alignment))
    return records


def contents(text, _gnu):
    return [
        re.split(r"\s{2,}", line.strip(), maxsplit=1)[0]
        for line in text.splitlines()
        if line.startswith("Contents of section ") or re.match(r"^\s+[0-9a-f]+ [0-9a-f]{2}", line)
    ]


for file in FILES:
    compare("readelf", ["-h"], file, header)
    compare("readelf", ["-S"], file, sections, ["-WS"])
    compare("readelf", ["-l"], file, programs, ["-Wl"])
    compare("readelf", ["-s"], file, symbols, ["-Ws"])
    compare("readelf", ["-r"], file, relocations, ["-Wr"])
    compare("objdump", ["-f"], file, objdump_header)
    compare("objdump", ["-h"], file, objdump_sections)
    compare("objdump", ["-s"], file, contents)
    for flags in ([], ["-g"], ["-u"], ["-n"]):
        compare("nm", flags, file, lambda text, _gnu: text)
    compare("size", [], file, lambda text, _gnu: text)

print("All inspection records match GNU Binutils on the reference fixtures.")
