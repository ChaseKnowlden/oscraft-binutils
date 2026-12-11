# oscraft-binutils

An original Rust reimplementation of GNU Binutils for oscraft. See the [roadmap](ROADMAP.md) for the planned tools and milestones.

## Workspace

- `crates/object` provides the library boundary for shared binary-format readers and writers.
- `crates/cli` provides the `oscraft-binutils` command-line entry point. The bootstrap CLI supports `--help` and `--version`.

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

## Reference fixtures

The [assembly sources](fixtures/source) produce two relocatable objects, one with an external call relocation, an indexed archive, and a statically linked executable. The generator derives a truncated ELF header, an ELF file with an out-of-bounds section-table offset, and an archive with a partial member header. Rust tests use the checked-in bytes on both hosts. CI regenerates them on Ubuntu and compares them byte for byte.

On x86-64 Ubuntu 24.04 with GNU Binutils 2.42 installed, run from the repository root:

```sh
sh fixtures/generate.sh
git diff --exit-code -- fixtures/reference
```

To run the same generator from another host with Docker:

```sh
docker run --rm --platform linux/amd64 -v "$PWD:/work" -w /work ubuntu:24.04 \
  sh -ec 'apt-get update -qq && apt-get install -y -qq binutils && sh fixtures/generate.sh'
```

Pass an output directory to `fixtures/generate.sh` to regenerate into a separate location.
