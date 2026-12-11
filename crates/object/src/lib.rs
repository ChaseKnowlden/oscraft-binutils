//! Shared binary-format library for the oscraft assembler, linker, and inspection tools.
//! The ELF module provides checked views over x86-64 ELF64 input.

#![forbid(unsafe_code)]

pub mod archive;
pub mod dwarf;
pub mod elf;
pub mod relocatable;
