# oscraft-binutils

An original Rust reimplementation of GNU Binutils for oscraft. See the [roadmap](ROADMAP.md) for the planned tools and milestones.

## Workspace

- `crates/object` provides the shared, checked ELF64 reader and its borrowed section, symbol, and relocation views.
- `crates/cli` provides the inspection commands as standalone binaries and as `oscraft-binutils` subcommands.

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

## Build and test

Install Rust with [rustup](https://rustup.rs/). The workspace toolchain file selects Rust, rustfmt, and Clippy.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --locked --workspace
cargo test --locked --workspace
```

## ELF inspection commands

Use `cargo run --bin readelf -- -h fixtures/reference/start.o` or
`cargo run -- readelf -h fixtures/reference/start.o`. After building, the
standalone binaries are also available under `target/debug`.

| Command | Options and output |
| --- | --- |
| `readelf` | `-h` file header, `-S` section headers, `-l` program headers, `-s` static and dynamic symbol tables, `-r` REL and RELA records, `-a` all of these views. Section and segment flags are hexadecimal bitmasks. |
| `nm` | Static symbols in BSD-style address, type letter, and name columns. `-g` selects external symbols, `-u` selects undefined symbols, and `-n` sorts by value. The default sort is by name in byte order. |
| `size` | Berkeley-style text, data, BSS, decimal total, and hexadecimal total columns. Read-only allocated data is included in text. |
| `objdump` | `-f` file format, architecture, and entry address, `-h` section sizes, addresses, offsets, and alignments, `-s` hexadecimal section contents. |

The commands accept multiple file operands and `--` as the option terminator.
Use `--help` for each command's usage. The reader supports little-endian x86-64
ELF64. GNU presentation details, archive inspection, and instruction disassembly
remain outside this milestone's command subset.

## Reference fixtures

The [assembly sources](fixtures/source) produce two relocatable objects, one with an external call relocation, an indexed archive, and a statically linked executable. The generator derives a truncated ELF header, an ELF file with an out-of-bounds section-table offset, and an archive with a partial member header. Rust tests use the checked-in bytes on both hosts. CI regenerates them on Ubuntu, compares them byte for byte, and checks the inspection commands against GNU output.

On x86-64 Ubuntu 24.04 with GNU Binutils 2.42 installed, run from the repository root:

```sh
sh fixtures/generate.sh
git diff --exit-code -- fixtures/reference
cargo build --locked --workspace
python3 fixtures/compare-gnu.py
```

To run the same generator from another host with Docker:

```sh
docker run --rm --platform linux/amd64 -v "$PWD:/work" -w /work ubuntu:24.04 \
  sh -ec 'apt-get update -qq && apt-get install -y -qq binutils && sh fixtures/generate.sh'
```

Pass an output directory to `fixtures/generate.sh` to regenerate into a separate location.
