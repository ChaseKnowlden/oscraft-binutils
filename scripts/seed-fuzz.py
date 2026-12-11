"""Seed each parser with repository fixtures and small valid DWARF programs."""

from pathlib import Path
import shutil
import struct

ROOT = Path(__file__).resolve().parent.parent
REFERENCES = ROOT / "fixtures/reference"
CORPUS = ROOT / "fuzz/corpus"


def seed(target, names):
    destination = CORPUS / target
    destination.mkdir(parents=True, exist_ok=True)
    for name in names:
        shutil.copyfile(REFERENCES / name, destination / name)
    for regression in sorted((ROOT / "fuzz/regressions" / target).glob("*")):
        if regression.is_file():
            shutil.copyfile(regression, destination / f"regression-{regression.name}")


seed("elf", ("start.o", "status.o", "static-executable", "truncated.elf", "invalid-section-offset.elf"))
seed("archive", ("libstatus.a", "truncated.a"))
seed("dwarf", ())

header = bytes([1, 1, 1, 251, 14, 13, 0, 1, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1])
program = b"\x00\x09\x02" + struct.pack("<Q", 0x401000) + b"\x01\x02\x04\x00\x01\x01"
legacy = header + b"\0seed.s\0\0\0\0\0"
# DWARF 5 tables use inline paths and an unsigned directory index.
modern = header + b"\x01\x01\x08\x01src\0\x02\x01\x08\x02\x0f\x01seed.s\0\0"
for version, tables in ((4, legacy), (5, modern)):
    unit = struct.pack("<H", version)
    if version == 5:
        unit += b"\x08\0"
    unit += struct.pack("<I", len(tables)) + tables
    if version == 5:
        unit += b"\x04\0"  # Use file entry zero.
    unit += program
    (CORPUS / "dwarf" / f"line-v{version}").write_bytes(struct.pack("<I", len(unit)) + unit)
