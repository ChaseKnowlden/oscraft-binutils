# oscraft-binutils roadmap

oscraft-binutils is the oscraft module for reimplementing GNU Binutils from scratch in Rust. The first milestones establish a usable toolchain for oscraft, followed by broader GNU compatibility across tools, architectures, and object formats.

The first target is little-endian ELF64 on x86-64, matching the oscraft kernel. The x86-64 UEFI loader uses PE32+. The [compatibility baseline](README.md#compatibility-baseline) records the first hosts, assembler dialect, and reference tools. The milestone order reflects dependencies. Each milestone has an exit criterion so progress can be verified against working artifacts.

## 0. Establish the Rust workspace

- [x] Set up Cargo packages for shared binary-format code and command-line tools. Keep object-file parsing reusable by the assembler, linker, and inspection tools.
- [x] Document the first host and target combinations, assembler dialect, object format, and GNU Binutils reference version and configuration.
- [x] Define the implementation policy. Use public format and ABI specifications and observable GNU behavior as references, with original Rust implementations. Use GNU tools as development and test oracles.
- [x] Set up formatting, linting, tests, and CI. Add reproducible fixtures for small objects, executables, archives, and malformed inputs.

**Exit criterion** — A clean checkout builds and tests in CI, and contributors can reproduce the reference fixtures using the documented commands.

## 1. Read and inspect ELF objects

- [x] Build checked readers for ELF headers, section and program headers, string and symbol tables, and relocation records.
- [x] Implement core inspection commands: `readelf` for ELF structure, `nm` for symbols, `size` for section sizes, and `objdump` for file metadata and section contents. Disassembly is tracked in milestone 4.
- [x] Publish the [supported options and output formats](README.md#elf-inspection-commands). Cover truncated files, invalid offsets, and unsupported ELF variants with diagnostic tests.

**Exit criterion** — The tools inspect representative GNU-generated relocatable and executable files. Tests compare decoded records with GNU output and verify graceful handling of malformed files.

## 2. Produce objects and archives

- [x] Add an ELF relocatable writer for sections, symbols, and relocations.
- [x] Implement the first `as` subset, including source locations, labels, expressions, section and alignment directives, and the instructions exercised by the startup fixture. For x86-64, support the [documented GNU assembler Intel-syntax subset](README.md#assembling-and-archiving) and prioritize other dialects based on real inputs.
- [x] Implement `ar` and `ranlib` for ordinary archives, deterministic creation, and archive symbol indexes. Cover listing, extraction, and member updates.

**Exit criterion** — GNU tools can inspect and consume objects and indexed archives produced by the Rust tools, and representative assembly fixtures match GNU instruction encodings and relocations.

## 3. Link and boot oscraft

- [x] Implement static `ld` support for relocatable ELF objects and archives, including symbol resolution, archive member selection, section placement, alignment, entry points, and the first target's required relocations.
- [x] Implement the [linker-script subset for the boot fixture](README.md#static-linking-and-binary-editing) and test section addresses, load segments, and image layout. Add `objcopy` for section selection and raw binary export, plus `strip` for symbol and debug-section removal.
- [x] Verify mixed GNU and Rust pipelines in both directions and boot the [freestanding fixture in QEMU with OVMF](README.md#emulator-checkpoint).
- [ ] Build and boot the parent oscraft operating system when its kernel, UEFI loader, and image build are available. Confirm the final layout and script requirements against that build.

**Exit criterion** — A reproducible oscraft build produces a bootable image using the Rust assembler, archiver, linker, and any required image conversion. The emulator reaches a documented boot checkpoint.

## 4. Expand GNU compatibility

- [x] Add Intel-syntax x86-64 disassembly for the assembler's instruction subset, uncompressed DWARF line tables, `addr2line`, and basic demangling and symbol inspection.
- [x] Add relocatable RELA links, static library search, and section garbage collection with `KEEP` and forced symbols. Exercise the supported modes against GNU.
- [ ] Expand instruction coverage, DWARF formats, scripts, symbol versioning, shared objects, and dynamic linking as downstream workloads require them.
- [ ] Add architectures, endianness variants, and object formats incrementally. For each addition, specify the ABI and test assembly, disassembly, relocation, linking, and interoperability where supported.
- [x] Record the supported target, tools, and options, and track pending GNU commands in the [compatibility matrix](README.md#compatibility-matrix).

**Exit criterion** — Every supported tool, option, format, and target is recorded in the compatibility matrix with test coverage. Newly supported targets have an end-to-end fixture.

## 5. Release and maintain

- [x] Document [installation](README.md#installation) and target compatibility, and prepare versioned source and binary publication with release notes and checksums.
- [x] Publish v0.1.0 and verify the downloaded source, x86-64 Linux, and Apple Silicon macOS archives against the published SHA-256 checksums. [Release](https://github.com/ChaseKnowlden/oscraft-binutils/releases/tag/v0.1.0) · [Successful workflow run](https://github.com/ChaseKnowlden/oscraft-binutils/actions/runs/48794776619/attempts/2) · [SHA256SUMS](https://github.com/ChaseKnowlden/oscraft-binutils/releases/download/v0.1.0/SHA256SUMS)
- [x] Gate publication on Rust tests, GNU differential tests, mixed-toolchain interoperability, the QEMU/OVMF boot fixture, native package checks, and parser fuzz smoke tests. Preserve failing fuzz inputs as CI artifacts and replay checked-in regressions.
- [x] Track startup time, throughput, peak memory use, and output size on representative workloads in per-host CI benchmark reports.

**Exit criterion** — A tagged release can be installed from its published artifacts and used to reproduce the documented QEMU/OVMF boot checkpoint. Full oscraft operating-system boot remains tracked in Milestone 3.

## v0.2.0 plan

### First priority — Boot the parent oscraft system

- [ ] Agree on the boot contract with the parent project and pin a revision containing its UEFI loader, kernel entry, and image build. Record the seed toolchain, compiler and linker invocations, object formats, linker scripts, QEMU machine, OVMF firmware, disk layout, and expected serial checkpoints. The parent currently provides the boot ABI. Its loader, kernel, and image build are dependencies for this gate. [Parent oscraft roadmap](https://github.com/ChaseKnowlden/oscraft/blob/main/ROADMAP.md)
- [ ] Build the real x86-64 ELF kernel from its startup and compiler-emitted objects using oscraft `as` for supported startup sources, `ar`/`ranlib` for static libraries, and `ld` for the final ELF. Use `objcopy` or `strip` where the image build requires them. Verify entry point, VMA and LMA, page alignment, load permissions, and zero-filled BSS against the loader contract.
- [ ] Put the real PE32+ UEFI loader and ELF kernel on the EFI System Partition and boot the image in QEMU with OVMF. Use the parent's pinned stage-zero LLD for the EFI loader while establishing the first end-to-end boot. Add the limited x64 COFF input and PE32+ EFI output required by the actual loader so the oscraft linker can take over that step. Validate the EFI subsystem, entry RVA, section alignment, and base relocations at a rebased load address.
- [ ] Add a CI boot gate for the pinned parent revision. Require serial evidence that the original loader exited boot services and the kernel accepted the versioned handoff and reached a controlled shutdown. Include a missing-kernel or invalid-ELF case with the expected loader diagnostic. Keep the existing freestanding fixture as a fast smoke test.

### GNU compatibility work in boot dependency order

1. **Linker scripts and image layout.** Implement the constructs required by the parent scripts, starting with linker-defined symbols and the `PHDRS`, `AT()`/`AT>`, and `MEMORY` features the build uses. Compare entry points, load segments, symbol values, and raw image ranges with the reference linker. Test permission boundaries, BSS, and overflow diagnostics.
2. **Compiler-produced objects and archives.** Inspect the pinned Rust/LLVM seed output and close the gaps it exposes in relocations, COMDAT selection, and archive group rescans. Add only the x86-64 GNU assembler forms required by startup code and the corresponding disassembly needed to diagnose failures. Verify mixed GNU and Rust links in both directions and compare instruction bytes, relocation records, and executable behavior.
3. **Boot inspection and debugging.** Extend `readelf`, `objdump`, `objcopy`, and `strip` for the ELF and EFI artifacts and flags exercised by the build. Extend DWARF lookup only where the pinned kernel's debug output requires it. Shared objects, symbol versioning, dynamic linking, and other architectures remain follow-on work.

### Reference baseline and release gate

Use the local Binutils 2.47 source tree at `/Users/chase/dev/projects/original-sources/binutils-2.47` as a behavior reference. Start with `ld/ld.texi` and `ld/testsuite/ld-scripts` for scripts and layout, `ld/testsuite/ld-x86-64` and `gas/doc/c-i386.texi` for x86-64, `ld/emulparams/i386pep.sh` and `ld/testsuite/ld-pe` for PE, and `binutils/doc/binutils.texi` for inspection and conversion. Write original Rust implementations and project fixtures. Keep the GNU 2.42 regression job and add a pinned 2.47 differential job with documented target and emulation settings. Run GNU tools in the reference tests and keep the parent boot build on its own toolchain.

**Release gate** — Build the pinned parent image using the installed v0.2.0 candidate package, boot it through the real loader-to-kernel handoff, and record the toolchain manifest and serial log. Require the ELF and PE paths used by the build, both GNU differential baselines, mixed-toolchain tests, fuzz smoke tests, and native package checks to pass before tagging. Update the compatibility matrix with the verified options and artifact formats.
