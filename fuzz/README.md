# Parser fuzzing

The fuzz workspace uses libFuzzer and AddressSanitizer. It exercises the ELF
reader and its lazy records, ordinary archive decoding, and the DWARF line
program and string tables. Release binaries have no fuzzing dependencies.

Run the CI smoke tests on a supported Rust host with Clang and Python 3.

```sh
rustup toolchain install nightly-2026-11-25 --profile minimal
cargo +nightly-2026-11-25 install cargo-fuzz --version 0.13.2 --locked
cargo +nightly-2026-11-25 fetch --locked --manifest-path fuzz/Cargo.toml
python3 scripts/seed-fuzz.py
for parser in elf archive dwarf; do
  CARGO_NET_OFFLINE=true cargo +nightly-2026-11-25 fuzz run "$parser" -- -seed=1337 -runs=3000 -max_len=16384 || exit 1
done
```

Omit `-runs=3000` for a longer local run. The seed script incorporates the
checked-in valid and malformed GNU fixtures, two small DWARF line programs,
and any files in `fuzz/regressions/<target>/`. It leaves locally discovered
inputs in `fuzz/corpus/`.

LibFuzzer writes failing inputs under `fuzz/artifacts/<target>/`. CI uploads
that directory on failure. Minimize a failure with
`cargo +nightly-2026-11-25 fuzz tmin <target> <input>`, fix the parser, and
replay the minimized input using
`cargo +nightly-2026-11-25 fuzz run <target> <input>`.
Keep the minimized file in the target's regression directory so later runs
seed it automatically.
