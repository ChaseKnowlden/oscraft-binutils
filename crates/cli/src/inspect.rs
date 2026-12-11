use std::{io::Write, path::Path};

use oscraft_object::elf::{Elf, SHT_DYNSYM, SHT_NOBITS, SHT_REL, SHT_RELA, SHT_SYMTAB, Symbol};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const SHF_WRITE: u64 = 1;
const SHF_ALLOC: u64 = 2;
const SHF_EXECINSTR: u64 = 4;
const SHN_ABS: u32 = 0xfff1;
const SHN_COMMON: u32 = 0xfff2;

pub fn readelf(
    elf: &Elf<'_>,
    path: &Path,
    options: &[char],
    multiple: bool,
    out: &mut impl Write,
) -> Result {
    let selected = |flag| options.contains(&flag) || options.contains(&'a');
    if multiple {
        writeln!(out, "\nFile: {}", path.display())?;
    }
    if selected('h') {
        let h = &elf.header;
        let file_type = match h.file_type {
            0 => "NONE",
            1 => "REL",
            2 => "EXEC",
            3 => "DYN",
            4 => "CORE",
            _ => "UNKNOWN",
        };
        writeln!(out, "ELF Header:")?;
        writeln!(out, "  Class: ELF64")?;
        writeln!(out, "  Data: little endian")?;
        writeln!(out, "  OS/ABI: {}", h.os_abi)?;
        writeln!(out, "  ABI Version: {}", h.abi_version)?;
        writeln!(out, "  Type: {file_type} ({:#x})", h.file_type)?;
        writeln!(out, "  Machine: x86-64")?;
        writeln!(out, "  Entry point address: {:#x}", h.entry)?;
        writeln!(out, "  Start of program headers: {}", h.program_offset)?;
        writeln!(out, "  Start of section headers: {}", h.section_offset)?;
        writeln!(out, "  Flags: {:#x}", h.flags)?;
        writeln!(out, "  Number of program headers: {}", h.program_count)?;
        writeln!(out, "  Number of section headers: {}", h.section_count)?;
        writeln!(
            out,
            "  Section header string table index: {}",
            h.section_names
        )?;
    }
    if selected('S') {
        writeln!(out, "Section Headers:")?;
        writeln!(
            out,
            "  [Nr] Name Type Address Offset Size EntSize Flags Link Info Align"
        )?;
        for index in 0..elf.header.section_count {
            let s = elf.section(index)?;
            writeln!(
                out,
                "  [{index:2}] {:<18} {:<14} {:016x} {:06x} {:06x} {:02x} {:x} {} {} {}",
                name(s.name),
                section_type(s.kind),
                s.address,
                s.offset,
                s.size,
                s.entry_size,
                s.flags,
                s.link,
                s.info,
                s.alignment,
            )?;
        }
    }
    if selected('l') {
        writeln!(out, "Program Headers:")?;
        writeln!(
            out,
            "  Type Offset VirtAddr PhysAddr FileSiz MemSiz Flags Align"
        )?;
        for p in elf.programs() {
            let kind = match p.kind {
                0 => "NULL".into(),
                1 => "LOAD".into(),
                2 => "DYNAMIC".into(),
                3 => "INTERP".into(),
                4 => "NOTE".into(),
                6 => "PHDR".into(),
                7 => "TLS".into(),
                0x6474_e551 => "GNU_STACK".into(),
                0x6474_e552 => "GNU_RELRO".into(),
                other => format!("{other:#x}"),
            };
            writeln!(
                out,
                "  {kind:<12} {:#08x} {:#018x} {:#018x} {:#08x} {:#08x} {:x} {:#x}",
                p.offset,
                p.virtual_address,
                p.physical_address,
                p.file_size,
                p.memory_size,
                p.flags,
                p.alignment,
            )?;
        }
    }
    if selected('s') {
        for index in 0..elf.header.section_count {
            let s = elf.section(index)?;
            if !matches!(s.kind, SHT_SYMTAB | SHT_DYNSYM) {
                continue;
            }
            writeln!(out, "\nSymbol table '{}':", name(s.name))?;
            writeln!(out, "  Num Value Size Type Bind Vis Ndx Name")?;
            for (number, symbol) in elf.symbols(index)?.enumerate() {
                let symbol = symbol?;
                let section = match (symbol.extended_section_index, symbol.section_index) {
                    (false, 0) => "UND".into(),
                    (false, SHN_ABS) => "ABS".into(),
                    (false, SHN_COMMON) => "COM".into(),
                    (_, index) => index.to_string(),
                };
                let kind = match symbol.kind {
                    0 => "NOTYPE",
                    1 => "OBJECT",
                    2 => "FUNC",
                    3 => "SECTION",
                    4 => "FILE",
                    5 => "COMMON",
                    6 => "TLS",
                    10 => "IFUNC",
                    _ => "UNKNOWN",
                };
                let bind = match symbol.binding {
                    0 => "LOCAL",
                    1 => "GLOBAL",
                    2 => "WEAK",
                    10 => "UNIQUE",
                    _ => "UNKNOWN",
                };
                let visibility =
                    ["DEFAULT", "INTERNAL", "HIDDEN", "PROTECTED"][symbol.visibility as usize];
                let mut label = symbol.name;
                if label.is_empty() && symbol.kind == 3 && symbol.section_index != 0 {
                    label = elf.section(u64::from(symbol.section_index))?.name;
                }
                writeln!(
                    out,
                    "  {number:3}: {:016x} {} {kind} {bind} {visibility} {section} {}",
                    symbol.value,
                    symbol.size,
                    name(label)
                )?;
            }
        }
    }
    if selected('r') {
        for index in 0..elf.header.section_count {
            let s = elf.section(index)?;
            if !matches!(s.kind, SHT_REL | SHT_RELA) {
                continue;
            }
            let symbols = elf
                .symbols(u64::from(s.link))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            writeln!(out, "\nRelocation section '{}':", name(s.name))?;
            writeln!(out, "  Offset Info Type SymbolValue SymbolName Addend")?;
            for relocation in elf.relocations(index)? {
                let r = relocation?;
                let symbol = &symbols[r.symbol_index as usize];
                let label =
                    if symbol.name.is_empty() && symbol.kind == 3 && symbol.section_index != 0 {
                        elf.section(u64::from(symbol.section_index))?.name
                    } else {
                        symbol.name
                    };
                let info = (u64::from(r.symbol_index) << 32) | u64::from(r.kind);
                let addend = r
                    .addend
                    .map_or_else(|| String::from("-"), |value| value.to_string());
                writeln!(
                    out,
                    "  {:016x} {info:016x} {} {:016x} {} {addend}",
                    r.offset,
                    relocation_type(r.kind),
                    symbol.value,
                    name(label)
                )?;
            }
        }
    }
    if options.contains(&'L') {
        writeln!(out, "Decoded DWARF line table:")?;
        for row in oscraft_object::dwarf::lines(elf)? {
            writeln!(
                out,
                "{:#x} {:#x} {}:{}",
                row.address,
                row.end,
                row.path.display(),
                row.line
            )?;
        }
    }

    Ok(())
}

pub fn nm(
    elf: &Elf<'_>,
    path: &Path,
    options: &[char],
    multiple: bool,
    out: &mut impl Write,
) -> Result {
    let mut symbols = Vec::new();
    for index in 0..elf.header.section_count {
        if elf.section(index)?.kind
            != if options.contains(&'D') {
                SHT_DYNSYM
            } else {
                SHT_SYMTAB
            }
        {
            continue;
        }
        for symbol in elf.symbols(index)? {
            let symbol = symbol?;
            if symbol.name.is_empty()
                || matches!(symbol.kind, 3 | 4)
                || (options.contains(&'g') && symbol.binding == 0)
                || (options.contains(&'u') && !symbol.is_undefined())
            {
                continue;
            }
            symbols.push(symbol);
        }
    }
    symbols.sort_by(|left, right| {
        let names = || left.name.cmp(right.name);
        if options.contains(&'n') {
            right
                .is_undefined()
                .cmp(&left.is_undefined())
                .then(left.value.cmp(&right.value))
                .then_with(names)
        } else {
            names()
        }
    });
    if multiple {
        writeln!(out, "\n{}:", path.display())?;
    }
    for symbol in symbols {
        let kind = symbol_letter(elf, &symbol)?;
        let label = name(symbol.name);
        let label = if options.contains(&'C') {
            crate::demangle::name(&label)
        } else {
            label
        };
        if symbol.is_undefined() {
            writeln!(out, "                 {kind} {label}")?;
        } else {
            let value = if symbol.section_index == SHN_COMMON && !symbol.extended_section_index {
                symbol.size
            } else {
                symbol.value
            };
            if options.contains(&'S') && symbol.size != 0 {
                writeln!(out, "{value:016x} {:016x} {kind} {label}", symbol.size)?;
            } else {
                writeln!(out, "{value:016x} {kind} {label}")?;
            };
        }
    }
    Ok(())
}

fn symbol_letter(elf: &Elf<'_>, symbol: &Symbol<'_>) -> Result<char> {
    let index = symbol.section_index;
    let plain = !symbol.extended_section_index;
    let undefined = symbol.is_undefined();
    if symbol.binding == 2 {
        let kind = if symbol.kind == 1 { 'V' } else { 'W' };
        return Ok(if undefined {
            kind.to_ascii_lowercase()
        } else {
            kind
        });
    }
    if symbol.binding == 10 {
        return Ok('u');
    }
    if undefined {
        return Ok('U');
    }
    if symbol.kind == 10 {
        return Ok('i');
    }
    let kind = if plain && index >= 0xff00 {
        match index {
            SHN_ABS => 'A',
            SHN_COMMON => 'C',
            _ => '?',
        }
    } else {
        let section = elf.section(u64::from(index))?;
        match (section.kind, section.flags) {
            (_, flags) if flags & SHF_EXECINSTR != 0 => 'T',
            (SHT_NOBITS, flags) if flags & SHF_ALLOC != 0 => 'B',
            (_, flags) if flags & (SHF_ALLOC | SHF_WRITE) == (SHF_ALLOC | SHF_WRITE) => 'D',
            (_, flags) if flags & SHF_ALLOC != 0 => 'R',
            _ => 'N',
        }
    };
    Ok(if symbol.binding == 0 {
        kind.to_ascii_lowercase()
    } else {
        kind
    })
}

pub fn size(elf: &Elf<'_>, path: &Path, out: &mut impl Write) -> Result {
    let (mut text, mut data, mut bss) = (0u128, 0u128, 0u128);
    for index in 0..elf.header.section_count {
        let section = elf.section(index)?;
        if section.flags & SHF_ALLOC == 0 {
            continue;
        }
        let bucket = if section.kind == SHT_NOBITS {
            &mut bss
        } else if section.flags & SHF_WRITE != 0 && section.flags & SHF_EXECINSTR == 0 {
            &mut data
        } else {
            &mut text
        };
        *bucket += u128::from(section.size);
    }
    let total = text + data + bss;
    writeln!(
        out,
        "{text:7}\t{data:7}\t{bss:7}\t{total:7}\t{total:7x}\t{}",
        path.display()
    )?;
    Ok(())
}

pub fn objdump(elf: &Elf<'_>, path: &Path, options: &[char], out: &mut impl Write) -> Result {
    writeln!(out, "\n{}:     file format elf64-x86-64", path.display())?;
    if options.contains(&'f') {
        writeln!(out, "architecture: i386:x86-64")?;
        writeln!(out, "start address {:#018x}", elf.header.entry)?;
    }
    if options.contains(&'h') {
        writeln!(out, "\nSections:")?;
        writeln!(
            out,
            "Idx Name               Size     VMA              File off Algn"
        )?;
        let mut display_index = 0;
        for index in 1..elf.header.section_count {
            let section = elf.section(index)?;
            if !objdump_visible(section.kind, section.flags) {
                continue;
            }
            writeln!(
                out,
                "{:3} {:<18} {:08x} {:016x} {:08x} {}",
                display_index,
                name(section.name),
                section.size,
                section.address,
                section.offset,
                section.alignment
            )?;
            display_index += 1;
        }
    }
    if options.contains(&'s') {
        for index in 1..elf.header.section_count {
            let section = elf.section(index)?;
            if !objdump_visible(section.kind, section.flags) {
                continue;
            }
            let contents = elf.section_data(&section)?;
            if contents.is_empty() {
                continue;
            }
            writeln!(out, "Contents of section {}:", name(section.name))?;
            for (row, bytes) in contents.chunks(16).enumerate() {
                let address = section
                    .address
                    .checked_add((row * 16) as u64)
                    .ok_or("section address overflow")?;
                write!(out, " {address:04x}")?;
                for group in bytes.chunks(4) {
                    write!(out, " ")?;
                    for byte in group {
                        write!(out, "{byte:02x}")?;
                    }
                }
                writeln!(out)?;
            }
        }
    }
    if options.contains(&'d') {
        for index in 1..elf.header.section_count {
            let section = elf.section(index)?;
            if section.flags & SHF_EXECINSTR == 0 {
                continue;
            }
            let bytes = elf.section_data(&section)?;
            if bytes.is_empty() {
                continue;
            }
            writeln!(out, "\nDisassembly of section {}:", name(section.name))?;
            let mut offset = 0;
            while offset < bytes.len() {
                let address = section
                    .address
                    .checked_add(offset as u64)
                    .ok_or("instruction address overflow")?;
                let (length, instruction) = crate::disasm::instruction(&bytes[offset..], address);
                write!(out, "  {address:x}:")?;
                for byte in &bytes[offset..offset + length] {
                    write!(out, " {byte:02x}")?;
                }
                writeln!(out, "\t{instruction}")?;
                offset += length;
            }
        }
    }

    Ok(())
}

fn objdump_visible(kind: u32, flags: u64) -> bool {
    flags & SHF_ALLOC != 0 || !matches!(kind, 0 | SHT_SYMTAB | SHT_REL | SHT_RELA | 3 | 18)
}

fn name(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).escape_debug().to_string()
}

fn section_type(kind: u32) -> String {
    match kind {
        0 => "NULL",
        1 => "PROGBITS",
        2 => "SYMTAB",
        3 => "STRTAB",
        4 => "RELA",
        5 => "HASH",
        6 => "DYNAMIC",
        7 => "NOTE",
        8 => "NOBITS",
        9 => "REL",
        11 => "DYNSYM",
        14 => "INIT_ARRAY",
        15 => "FINI_ARRAY",
        16 => "PREINIT_ARRAY",
        17 => "GROUP",
        18 => "SYMTAB_SHNDX",
        other => return format!("{other:#x}"),
    }
    .into()
}

fn relocation_type(kind: u32) -> String {
    match kind {
        0 => "R_X86_64_NONE",
        1 => "R_X86_64_64",
        2 => "R_X86_64_PC32",
        3 => "R_X86_64_GOT32",
        4 => "R_X86_64_PLT32",
        5 => "R_X86_64_COPY",
        6 => "R_X86_64_GLOB_DAT",
        7 => "R_X86_64_JUMP_SLOT",
        8 => "R_X86_64_RELATIVE",
        9 => "R_X86_64_GOTPCREL",
        10 => "R_X86_64_32",
        11 => "R_X86_64_32S",
        41 => "R_X86_64_GOTPCRELX",
        42 => "R_X86_64_REX_GOTPCRELX",
        other => return format!("{other:#x}"),
    }
    .into()
}
