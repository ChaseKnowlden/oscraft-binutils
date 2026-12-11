# Changelog

## 0.1.0

- Initial x86-64 ELF64 toolchain with an Intel-syntax assembler, deterministic
  archives, static and relocatable linking, and binary conversion and stripping.
- ELF inspection, x86-64 disassembly, and DWARF line lookup with `addr2line`.
- Native release packages for x86-64 Linux and Apple Silicon macOS.
- Release checks cover GNU Binutils 2.42 interoperability and the freestanding
  QEMU/OVMF boot fixture. The README lists the supported subsets and requirements.
