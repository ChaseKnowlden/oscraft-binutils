# oscraft-binutils

An original Rust reimplementation of GNU Binutils for oscraft. See the [roadmap](ROADMAP.md) for the planned tools and milestones.

## Workspace

- `crates/object` provides checked ELF64 readers, writers for relocatable objects and static executables, and ordinary archive readers and writers.
- `crates/cli` provides the assembler, linker, archive tools, binary editors, and inspection commands as standalone binaries and as `oscraft-binutils` subcommands.

## Compatibility baseline

| Area | Initial baseline |
| --- | --- |
| Rust build and test hosts | x86-64 Linux (`x86_64-unknown-linux-gnu`) and Apple Silicon macOS (`aarch64-apple-darwin`) |
| Binary target | oscraft on x86-64, little-endian ELF64, System V AMD64 ABI |
| Assembler dialect | GNU assembler Intel syntax with `.intel_syntax noprefix` |
| Firmware boundary | The oscraft UEFI loader is PE32+. The first ELF tools target the kernel and ELF userspace artifacts. |
| Reference tools | GNU Binutils 2.42 from Ubuntu 24.04 on x86-64 Linux. Fixtures select `as --64` and `ld -m elf_x86_64` explicitly and use deterministic GNU archive mode. |

Implement tool behavior in Rust using public format and ABI specifications and observable GNU command behavior. Keep the implementations original. Invoke GNU Binutils when generating reference fixtures or running interoperability and differential tests. The Rust workspace builds and runs without GNU Binutils as a runtime dependency.

References include the [ELF gABI](https://gabi.xinuos.com/), the [x86-64 psABI](https://gitlab.com/x86-psABIs/x86-64-ABI), and the [GNU Binutils 2.42 release](https://lists.gnu.org/archive/html/info-gnu/2024-01/msg00016.html).

## Installation

Release archives contain `oscraft-binutils` and the standalone tools under
`bin/`. Choose the archive for the **host running the tools**. Both archives
produce and inspect the same little-endian x86-64 ELF64 target files.

| Archive suffix | Verified host |
| --- | --- |
| `x86_64-unknown-linux-gnu.tar.gz` | Ubuntu 24.04 on x86-64 |
| `aarch64-apple-darwin.tar.gz` | macOS 15 on Apple Silicon |

Download the host archive and `SHA256SUMS` from
[GitHub Releases](https://github.com/ChaseKnowlden/oscraft-binutils/releases).
Verify the archive before extracting it. This example uses the Apple Silicon
filename. Substitute the version and host suffix for your download.

```sh
archive=oscraft-binutils-0.1.0-aarch64-apple-darwin.tar.gz
awk -v name="$archive" '$2 == name { print }' SHA256SUMS | shasum -a 256 -c -
mkdir -p "$HOME/.local/opt"
tar -xzf "$archive" -C "$HOME/.local/opt"
"$HOME/.local/opt/${archive%.tar.gz}/bin/oscraft-binutils" --version
```

On Linux, `sha256sum -c -` also accepts the checksum line. Invoke standalone
tools by their installed paths to keep the system toolchain available.

To install from a source archive or checkout, run from its root with Rustup.

```sh
cargo install --locked --path crates/cli --root "$HOME/.local/oscraft-binutils"
"$HOME/.local/oscraft-binutils/bin/oscraft-binutils" --version
```

## Build and test

Install Rust with [rustup](https://rustup.rs/). The workspace toolchain file selects Rust, rustfmt, and Clippy.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --locked --workspace
cargo test --locked --workspace
```

## Releases and benchmarks

CI builds and smoke-tests native packages on each supported host. GNU
differential checks and mixed-toolchain tests use optimized binaries, and the
QEMU/OVMF job boots the [fixture](#emulator-checkpoint) with tools extracted
from a Linux release archive. The release job also requires Rust unit tests
and the [parser fuzz smoke tests](fuzz/README.md).

A pushed `v<version>` tag triggers publication after all gates pass. The
tag must match the workspace version in `Cargo.toml`, with a corresponding
entry in [CHANGELOG.md](CHANGELOG.md). The workflow publishes both host
archives, a versioned source archive, release notes, and `SHA256SUMS`.
Branch and pull-request builds make the tested packages available as CI artifacts.

Run the benchmark suite on an installed package or a local release build.

```sh
cargo build --locked --workspace --release
python3 scripts/bench.py --bin-dir target/release
```

The JSON report records median wall time, input throughput, maximum child
peak RSS, and output bytes for startup, ELF inspection, archive listing,
static linking, and raw image export. It includes warmups and sample counts.
CI retains one report per release host. Compare reports from the same host
and configuration when evaluating an optimization.

## ELF inspection commands

Use `cargo run --bin readelf -- -h fixtures/reference/start.o` or
`cargo run -- readelf -h fixtures/reference/start.o`. After building, the
standalone binaries are also available under `target/debug`.

| Command | Options and output |
| --- | --- |
| `readelf` | `-h` file header, `-S` section headers, `-l` program headers, `-s` static and dynamic symbol tables, `-r` REL and RELA records, `-a` all of these views, `-wL` / `--debug-dump=decodedline` for line tables. Section and segment flags are hexadecimal bitmasks. |
| `nm` | Static symbols in BSD-style address, type letter, and name columns. `-g` selects external symbols, `-u` selects undefined symbols, `-n` sorts by value, `-D` selects dynamic symbols, `-S` displays available symbol sizes, and `-C` demangles supported names. The default sort is by name in byte order. |
| `size` | Berkeley-style text, data, BSS, decimal total, and hexadecimal total columns. Read-only allocated data is included in text. |
| `objdump` | `-f` file format, architecture, and entry address, `-h` section sizes, addresses, offsets, and alignments, `-s` hexadecimal section contents. |

The commands accept multiple file operands and `--` as the option terminator.
Use `--help` for each command's usage. The reader supports little-endian x86-64
ELF64. Archive members can be extracted with `ar` for ELF inspection. Disassembly
covers the assembler's integer and control-flow subset, including REX and
ModRM/SIB addressing. Unsupported bytes are displayed as `.byte` directives.

## Assembling and archiving

```sh
cargo build --locked --workspace
target/debug/as --64 -o start.o fixtures/source/start.s
target/debug/as -o status.o fixtures/source/status.s
target/debug/ar rcsD libstatus.a status.o
target/debug/ranlib libstatus.a
```

`as` reads one UTF-8 Intel-syntax source file or standard input (`-`) and
writes an x86-64 ELF64 relocatable object. It defaults to `a.out`.
Diagnostics identify the file, line, and statement column.

- **Source** supports named labels, `#` comments, decimal/hex/binary/octal
  integers, signed sums, symbol references with an addend, and differences
  between labels in the same section. The location counter is `.`.
- **Directives** include `.intel_syntax noprefix`, `.text`, `.data`,
  `.bss`, `.section` (PROGBITS and NOBITS with `a`, `w`, `x`, and
  `T` flags), `.globl`/`.global`/`.extern`, `.type`, `.size`,
  `.byte`, `.word`/`.short`, `.long`/`.int`, `.quad`, `.zero`/
  `.skip`/`.space`, and `.align`/`.balign`/`.p2align`. Alignment
  accepts an optional fill byte.
- **Instructions** cover 32-bit and 64-bit general-purpose register
  `mov`, `xor`, `and`, `or`, `add`, `sub`, `cmp`, and `test`
  with register or supported immediate operands, plus `movabs`.
  `mov` and `lea` support a 64-bit base with a constant displacement or
  RIP-relative addressing. For `mov`, a bare symbol source loads memory;
  `OFFSET FLAT:symbol` requests the address as an immediate.
  Also supported are register `push` and `pop`,
  direct and register-indirect `call` and `jmp`, all 16 conditional
  branches, `nop`, `ret`, `syscall`, `sysretq`, `iretq`, `ud2`, `hlt`,
  `cli`, `sti`, `cld`, `leave`, `swapgs`, `endbr64`, `int3`, `lodsb`,
  and `out dx, al/eax`.
- **Relocations** use ELF RELA records. Near branches use 32-bit
  displacements. Same-section local branches are resolved during assembly.
  External branches, RIP-relative references, and absolute 32-bit and
  64-bit references carry relocations for the linker.

`ar` supports replacing or adding members (`r`), appending (`q`),
deleting (`d`), listing (`t`), printing (`p`), extracting (`x`), and
rebuilding the index (`s`). Updates are deterministic and indexed by
default. `c` suppresses the creation notice, `D` selects the default
deterministic mode, and `S` omits the index on a member update.
`ranlib [-D] ARCHIVE...` rebuilds GNU-format indexes for defined global,
weak, and unique symbols from x86-64 ELF64 members. Ordinary archives can
also contain data members. Thin archives and indexes requiring 64-bit
archive offsets are outside this subset.

The bootstrap fixture exercises stack setup and external calls. The GNU
interop check compares section bytes and relocation records, reads and
updates archives in both directions, and links and runs a program using
a mixture of Rust and GNU outputs.

## Static linking and binary editing

```sh
target/debug/ld -static -m elf_x86_64 -o program start.o libstatus.a
target/debug/strip --strip-debug -o program.nodebug program
target/debug/objcopy -O binary -j .text program text.bin
```

- **`ld`** links x86-64 ELF64 relocatable objects and ordinary archives into
  static ELF executables. Inputs are processed left to right. Each archive
  is rescanned until it supplies no further needed members. The linker
  supports local, strong, weak, absolute, and COMMON symbols. It diagnoses
  duplicate strong definitions, unresolved references, and relocation
  field overflows. It applies `R_X86_64_{64,PC32,PLT32,32,32S,16,PC16,8,PC8,PC64}`
  and accepts both REL and RELA records for executable links.
  `-r` combines objects and selected archive members into ELF64 relocatable
  output, preserving RELA records, definitions, COMMON symbols, and unresolved
  references needed by relocations. `-L DIR` and `-l NAME` search explicit
  directories for static archives in input order. `-l :FILE` searches for an
  exact filename. `-u SYMBOL` seeds archive selection.
  `--gc-sections` walks relocations from the symbolic entry, `-u` symbols,
  linker-script `KEEP` patterns, and `SHF_GNU_RETAIN` input sections.
  `--no-gc-sections` restores the default.
- **`ld -T SCRIPT`** supports `ENTRY(symbol)`, `SECTIONS`, location
  assignments such as `. = 0x401000;`, output sections with an absolute
  address or `ALIGN(n)`, `*(section-patterns)`, `KEEP`, and
  `/DISCARD/`. Orphan sections follow the explicit layout. The default
  entry is `_start`, and the default layout starts at `0x401000`.
  `-e` overrides the entry and `-Ttext` overrides the default base.
  The linker uses virtual addresses as load addresses. Sections placed on
  the same page share segment permissions. Script-defined symbols,
  `MEMORY`, `PHDRS`, separate load addresses, COMDAT groups, TLS, dynamic
  linking, and PE output are outside this subset.
- **`objcopy`** accepts `-j` to keep sections and `-R` to remove them.
  `-O binary` exports selected file-backed allocated sections in load
  address order, with zero padding for gaps. ELF-to-ELF selection supports
  relocatable objects and non-allocated sections in static executables.
- **`strip`** defaults to `--strip-all` (`-s`). `--strip-debug` (`-g`)
  removes debug sections and preserves relocations needed for linking.
  It edits x86-64 ELF relocatable objects and static executables in place,
  or writes one input to a separate file with `-o`. The `objcopy` options
  `-S` and `-g` apply the same transformations.

### Emulator checkpoint

On Ubuntu 24.04 with QEMU, OVMF, Clang, and LLD installed, run:

```sh
cargo build --locked --workspace
python3 fixtures/check-boot.py
```

The fixture builds a freestanding ELF kernel test with the Rust assembler,
archiver, linker, strip, and objcopy. Clang and LLD build a stage-zero PE32+
wrapper for OVMF. QEMU boots the EFI application, enters the Rust-toolchain
kernel fixture, and verifies the `OSCRAFT_BINUTILS_BOOT` checkpoint and
debug exit status. The parent oscraft kernel and UEFI loader are still
roadmap items, so the full operating-system boot remains open.

## Compatibility matrix

The supported binary target is **little-endian x86-64 ELF64** using the
System V AMD64 ABI. Ubuntu x86-64 and Apple Silicon macOS are CI build
hosts. The QEMU/OVMF fixture uses a stage-zero tool to generate its PE32+
wrapper. PE/COFF, Mach-O, ELF32, big-endian ELF, and additional target
architectures are pending.

| Tool | Supported inputs and outputs | Test coverage |
| --- | --- | --- |
| `as` | GNU Intel-syntax subset to ELF64 RELA objects | GNU section bytes and relocations, QEMU boot |
| `ld` | ELF64 objects and ordinary archives to static executables or relocatable objects. Script subset, archive lookup, and section GC | Mixed GNU links, ELF layout, GC roots, QEMU boot |
| `ar`, `ranlib` | Ordinary archives, deterministic updates, GNU symbol index | Mixed GNU archive operations, duplicate names, QEMU boot |
| `objcopy`, `strip` | ELF section selection, raw load images, static symbol and debug stripping | GNU binary export and executable smoke tests |
| `readelf`, `size` | ELF headers, segments, sections, symbols, relocations, line tables, and Berkeley size totals | GNU inspection and DWARF fixtures |
| `nm` | Static and dynamic ELF symbols with filtering, sorting, sizes, and basic demangling | GNU symbol fixtures and demangled names |
| `objdump` | ELF file and section views, section bytes, and Intel-syntax x86-64 disassembly | GNU instruction boundaries and mnemonics |
| `addr2line` | Hexadecimal addresses in linked ELF, via arguments or stdin. `-e` selects the file, `-f` adds function symbols, `-s` displays basenames, and `-C` demangles names | GCC DWARF 2–5 output linked with GNU and Rust |
| Pending GNU tools | `c++filt`, `dlltool`, `elfedit`, `gprof`, `gprofng`, `nlmconv`, `strings`, `windmc`, and `windres` | Pending |

DWARF support covers uncompressed version 2–5 line tables with UTF-8 paths.
Function names come from ELF symbols. Inline call stacks, supplementary
debug files, and relocatable DWARF lookup are pending. Demangling covers
simple, non-template Itanium names with basic argument types and plain
legacy Rust paths.

## Reference fixtures

The [assembly sources](fixtures/source) produce two relocatable objects, one with an external call relocation, an indexed archive, and a statically linked executable. The generator derives a truncated ELF header, an ELF file with an out-of-bounds section-table offset, and an archive with a partial member header. Rust tests use the checked-in bytes on both hosts. CI regenerates them on Ubuntu, compares them byte for byte, and checks the inspection commands against GNU output.

On x86-64 Ubuntu 24.04 with GNU Binutils 2.42 installed, run from the repository root:

```sh
sh fixtures/generate.sh
git diff --exit-code -- fixtures/reference
cargo build --locked --workspace
python3 fixtures/compare-gnu.py
python3 fixtures/check-production.py
python3 fixtures/check-static.py
python3 fixtures/check-compat.py
```

To run the same generator from another host with Docker:

```sh
docker run --rm --platform linux/amd64 -v "$PWD:/work" -w /work ubuntu:24.04 \
  sh -ec 'apt-get update -qq && apt-get install -y -qq binutils && sh fixtures/generate.sh'
```

Pass an output directory to `fixtures/generate.sh` to regenerate into a separate location.
