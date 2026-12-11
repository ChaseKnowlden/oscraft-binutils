#!/bin/sh
set -eu

export LC_ALL=C
export SOURCE_DATE_EPOCH=0
umask 022

fixture_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
output_dir=${1:-"$fixture_dir/reference"}

for tool in as ar ld; do
    version=$("$tool" --version)
    first_line=${version%%'
'*}
    case "$first_line" in
        'GNU '*' 2.42') ;;
        *) printf 'Expected GNU Binutils 2.42 for %s, got %s\n' "$tool" "$first_line" >&2; exit 1 ;;
    esac
done

work_dir=$(mktemp -d)
trap 'rm -rf -- "$work_dir"' EXIT
mkdir -p -- "$output_dir"

(
    cd -- "$work_dir"
    as --64 -o start.o "$fixture_dir/source/start.s"
    as --64 -o status.o "$fixture_dir/source/status.s"
    ar rcsD libstatus.a status.o
    ld -m elf_x86_64 -static --build-id=none -e _start -o static-executable start.o libstatus.a

    dd if=start.o of=truncated.elf bs=1 count=16 2>/dev/null
    cp start.o invalid-section-offset.elf
    # ELF64 e_shoff is an eight-byte field at byte offset 40.
    printf '\377\377\377\377\377\377\377\377' |
        dd of=invalid-section-offset.elf bs=1 seek=40 conv=notrunc 2>/dev/null
    dd if=libstatus.a of=truncated.a bs=1 count=16 2>/dev/null
)

for fixture in start.o status.o libstatus.a static-executable truncated.elf invalid-section-offset.elf truncated.a; do
    cp -- "$work_dir/$fixture" "$output_dir/$fixture"
    chmod 0644 -- "$output_dir/$fixture"
done
