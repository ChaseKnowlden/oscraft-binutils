//! Checked, borrowed views of little-endian x86-64 ELF64 files.

use std::{error, fmt};

pub const SHT_SYMTAB: u32 = 2;
pub const SHT_RELA: u32 = 4;
pub const SHT_NOBITS: u32 = 8;
pub const SHT_REL: u32 = 9;
pub const SHT_DYNSYM: u32 = 11;
const SHT_STRTAB: u32 = 3;
const SHT_SYMTAB_SHNDX: u32 = 18;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Unsupported(&'static str),
    Invalid(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(field) => write!(out, "unsupported ELF {field}"),
            Self::Invalid(field) => write!(out, "invalid or truncated ELF {field}"),
        }
    }
}

impl error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Header {
    pub os_abi: u8,
    pub abi_version: u8,
    pub file_type: u16,
    pub machine: u16,
    pub entry: u64,
    pub flags: u32,
    pub program_offset: u64,
    pub section_offset: u64,
    pub program_count: u64,
    pub section_count: u64,
    pub section_names: u64,
}

#[derive(Debug)]
pub struct Section<'a> {
    pub name: &'a [u8],
    pub kind: u32,
    pub flags: u64,
    pub address: u64,
    pub offset: u64,
    pub size: u64,
    pub link: u32,
    pub info: u32,
    pub alignment: u64,
    pub entry_size: u64,
}

#[derive(Debug)]
pub struct Program {
    pub kind: u32,
    pub flags: u32,
    pub offset: u64,
    pub virtual_address: u64,
    pub physical_address: u64,
    pub file_size: u64,
    pub memory_size: u64,
    pub alignment: u64,
}

#[derive(Debug)]
pub struct Symbol<'a> {
    pub name: &'a [u8],
    pub value: u64,
    pub size: u64,
    pub binding: u8,
    pub kind: u8,
    pub visibility: u8,
    /// Raw ELF section index, or a resolved index if the raw value was SHN_XINDEX.
    pub section_index: u32,
    pub extended_section_index: bool,
}

impl Symbol<'_> {
    pub fn is_undefined(&self) -> bool {
        self.section_index == 0 && !self.extended_section_index
    }
}

#[derive(Debug)]
pub struct Relocation {
    pub offset: u64,
    pub kind: u32,
    pub symbol_index: u32,
    pub addend: Option<i64>,
}

#[derive(Debug)]
pub struct Elf<'a> {
    pub header: Header,
    bytes: &'a [u8],
    sections: &'a [u8],
    programs: &'a [u8],
    section_names: &'a [u8],
}

impl<'a> Elf<'a> {
    /// Validate the header, table ranges, and linked section types.
    ///
    /// Symbol and relocation record contents are validated when iterated.
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        if !bytes.starts_with(b"\x7fELF") {
            return Err(Error::Invalid("magic"));
        }
        let ident = range(bytes, 0, 16, "identification")?;
        if ident[4] != 2 {
            return Err(Error::Unsupported("class (expected ELF64)"));
        }
        if ident[5] != 1 {
            return Err(Error::Unsupported("byte order (expected little-endian)"));
        }
        let raw = range(bytes, 0, 64, "header")?;
        if ident[6] != 1 || u32_at(raw, 20) != 1 {
            return Err(Error::Unsupported("version"));
        }
        let machine = u16_at(raw, 18);
        if machine != 62 {
            return Err(Error::Unsupported("machine (expected x86-64)"));
        }
        if u16_at(raw, 52) != 64 {
            return Err(Error::Invalid("header size"));
        }

        let program_offset = u64_at(raw, 32);
        let section_offset = u64_at(raw, 40);
        let section_stride = u16_at(raw, 58);
        let mut program_count = u64::from(u16_at(raw, 56));
        let mut section_count = u64::from(u16_at(raw, 60));
        let mut section_names = u64::from(u16_at(raw, 62));
        if section_offset != 0 {
            if section_stride != 64 {
                return Err(Error::Invalid("section header size"));
            }
            let first = range(bytes, section_offset, 64, "section header zero")?;
            if section_count == 0 {
                section_count = u64_at(first, 32);
                if section_count == 0 {
                    return Err(Error::Invalid("extended section count"));
                }
            }
            if section_names == 0xffff {
                section_names = u64::from(u32_at(first, 40));
            }
            if program_count == 0xffff {
                program_count = u64::from(u32_at(first, 44));
            }
        } else if section_count != 0 || section_names != 0 || program_count == 0xffff {
            return Err(Error::Invalid("missing section header table"));
        }
        let sections = table(
            bytes,
            section_offset,
            section_count,
            64,
            "section header table",
        )?;
        if program_count != 0 && u16_at(raw, 54) != 56 {
            return Err(Error::Invalid("program header size"));
        }
        let programs = table(
            bytes,
            program_offset,
            program_count,
            56,
            "program header table",
        )?;
        let section_names_data = if section_names == 0 {
            b"".as_slice()
        } else {
            strings(bytes, sections, section_names)?
        };
        let elf = Self {
            header: Header {
                os_abi: ident[7],
                abi_version: ident[8],
                file_type: u16_at(raw, 16),
                machine,
                entry: u64_at(raw, 24),
                flags: u32_at(raw, 48),
                program_offset,
                section_offset,
                program_count,
                section_count,
                section_names,
            },
            bytes,
            sections,
            programs,
            section_names: section_names_data,
        };
        elf.validate()?;
        Ok(elf)
    }

    fn validate(&self) -> Result<()> {
        for program in self.programs() {
            if program.file_size != 0 {
                range(
                    self.bytes,
                    program.offset,
                    program.file_size,
                    "segment contents",
                )?;
            }
            if program.kind == 1 && program.file_size > program.memory_size {
                return Err(Error::Invalid("load segment size"));
            }
        }
        for index in 0..self.header.section_count {
            let section = self.section(index)?;
            self.section_data(&section)?;
            match section.kind {
                SHT_SYMTAB | SHT_DYNSYM => {
                    entry_count(&section, 24, "symbol table")?;
                    strings(self.bytes, self.sections, u64::from(section.link))?;
                }
                SHT_RELA | SHT_REL => {
                    entry_count(&section, relocation_width(section.kind), "relocation table")?;
                    self.symbol_table(u64::from(section.link))?;
                    if u64::from(section.info) >= self.header.section_count {
                        return Err(Error::Invalid("relocation target section index"));
                    }
                }
                SHT_SYMTAB_SHNDX => {
                    let count = entry_count(&section, 4, "extended symbol section indexes")?;
                    let symbols = self.symbol_table(u64::from(section.link))?;
                    if count != entry_count(&symbols, 24, "symbol table")? {
                        return Err(Error::Invalid("extended symbol section index count"));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn programs(&self) -> impl Iterator<Item = Program> + '_ {
        self.programs.as_chunks::<56>().0.iter().map(|raw| Program {
            kind: u32_at(raw, 0),
            flags: u32_at(raw, 4),
            offset: u64_at(raw, 8),
            virtual_address: u64_at(raw, 16),
            physical_address: u64_at(raw, 24),
            file_size: u64_at(raw, 32),
            memory_size: u64_at(raw, 40),
            alignment: u64_at(raw, 48),
        })
    }

    pub fn section(&self, index: u64) -> Result<Section<'a>> {
        let raw = section_header(self.sections, index)?;
        Ok(Section {
            name: string(self.section_names, u32_at(raw, 0))?,
            kind: u32_at(raw, 4),
            flags: u64_at(raw, 8),
            address: u64_at(raw, 16),
            offset: u64_at(raw, 24),
            size: u64_at(raw, 32),
            link: u32_at(raw, 40),
            info: u32_at(raw, 44),
            alignment: u64_at(raw, 48),
            entry_size: u64_at(raw, 56),
        })
    }

    pub fn section_data(&self, section: &Section<'_>) -> Result<&'a [u8]> {
        if matches!(section.kind, 0 | SHT_NOBITS) || section.size == 0 {
            return Ok(&[]);
        }
        range(self.bytes, section.offset, section.size, "section contents")
    }

    fn symbol_table(&self, section_index: u64) -> Result<Section<'a>> {
        let section = self.section(section_index)?;
        if !matches!(section.kind, SHT_SYMTAB | SHT_DYNSYM) {
            return Err(Error::Invalid("symbol table type"));
        }
        Ok(section)
    }

    pub fn symbols(&self, section_index: u64) -> Result<impl Iterator<Item = Result<Symbol<'a>>>> {
        let section = self.symbol_table(section_index)?;
        let names = strings(self.bytes, self.sections, u64::from(section.link))?;
        let mut extended_indexes = None;
        for raw in self.sections.as_chunks::<64>().0 {
            if u32_at(raw, 4) == SHT_SYMTAB_SHNDX && u64::from(u32_at(raw, 40)) == section_index {
                if extended_indexes.is_some() {
                    return Err(Error::Invalid(
                        "duplicate extended symbol section index table",
                    ));
                }
                extended_indexes = Some(range(
                    self.bytes,
                    u64_at(raw, 24),
                    u64_at(raw, 32),
                    "extended symbol section indexes",
                )?);
            }
        }
        let section_count = self.header.section_count;
        Ok(self
            .section_data(&section)?
            .as_chunks::<24>()
            .0
            .iter()
            .enumerate()
            .map(move |(index, raw)| {
                let raw_index = u16_at(raw, 6);
                let extended = raw_index == 0xffff;
                let index_value = if extended {
                    let indexes = extended_indexes
                        .ok_or(Error::Invalid("missing extended symbol section indexes"))?;
                    u32_at(indexes, index * 4)
                } else {
                    u32::from(raw_index)
                };
                if (extended || (1..0xff00).contains(&index_value))
                    && u64::from(index_value) >= section_count
                {
                    return Err(Error::Invalid("symbol section index"));
                }
                Ok(Symbol {
                    name: string(names, u32_at(raw, 0))?,
                    value: u64_at(raw, 8),
                    size: u64_at(raw, 16),
                    binding: raw[4] >> 4,
                    kind: raw[4] & 15,
                    visibility: raw[5] & 3,
                    section_index: index_value,
                    extended_section_index: extended,
                })
            }))
    }

    pub fn relocations(
        &self,
        section_index: u64,
    ) -> Result<impl Iterator<Item = Result<Relocation>>> {
        let section = self.section(section_index)?;
        if !matches!(section.kind, SHT_REL | SHT_RELA) {
            return Err(Error::Invalid("relocation table type"));
        }
        let width = relocation_width(section.kind);
        let symbol_count = self.symbol_table(u64::from(section.link))?.size / 24;
        Ok(self
            .section_data(&section)?
            .chunks_exact(width as usize)
            .map(move |raw| {
                let info = u64_at(raw, 8);
                let symbol_index = (info >> 32) as u32;
                if u64::from(symbol_index) >= symbol_count {
                    return Err(Error::Invalid("relocation symbol index"));
                }
                Ok(Relocation {
                    offset: u64_at(raw, 0),
                    kind: info as u32,
                    symbol_index,
                    addend: (width == 24).then(|| u64_at(raw, 16) as i64),
                })
            }))
    }
}

fn relocation_width(kind: u32) -> u64 {
    if kind == SHT_RELA { 24 } else { 16 }
}

fn entry_count(section: &Section<'_>, width: u64, field: &'static str) -> Result<u64> {
    if section.entry_size != width || !section.size.is_multiple_of(width) {
        return Err(Error::Invalid(field));
    }
    Ok(section.size / width)
}

fn section_header(sections: &[u8], index: u64) -> Result<&[u8]> {
    let offset = index
        .checked_mul(64)
        .ok_or(Error::Invalid("section index"))?;
    range(sections, offset, 64, "section index")
}

fn strings<'a>(bytes: &'a [u8], sections: &[u8], index: u64) -> Result<&'a [u8]> {
    let raw = section_header(sections, index)?;
    if u32_at(raw, 4) != SHT_STRTAB {
        return Err(Error::Invalid("string table type"));
    }
    let data = range(bytes, u64_at(raw, 24), u64_at(raw, 32), "string table")?;
    if !data.is_empty() && (data[0] != 0 || data.last() != Some(&0)) {
        return Err(Error::Invalid("string table terminators"));
    }
    Ok(data)
}

fn string(bytes: &[u8], offset: u32) -> Result<&[u8]> {
    if offset == 0 {
        return Ok(b"");
    }
    let tail = bytes
        .get(offset as usize..)
        .ok_or(Error::Invalid("string offset"))?;
    let end = tail
        .iter()
        .position(|&byte| byte == 0)
        .ok_or(Error::Invalid("string terminator"))?;
    Ok(&tail[..end])
}

fn table<'a>(
    bytes: &'a [u8],
    offset: u64,
    count: u64,
    width: u64,
    field: &'static str,
) -> Result<&'a [u8]> {
    if count == 0 {
        return Ok(&[]);
    }
    if offset < 64 {
        return Err(Error::Invalid(field));
    }
    let length = count.checked_mul(width).ok_or(Error::Invalid(field))?;
    range(bytes, offset, length, field)
}

fn range<'a>(bytes: &'a [u8], offset: u64, length: u64, field: &'static str) -> Result<&'a [u8]> {
    let offset = usize::try_from(offset).map_err(|_| Error::Invalid(field))?;
    let length = usize::try_from(length).map_err(|_| Error::Invalid(field))?;
    bytes
        .get(offset..)
        .and_then(|tail| tail.get(..length))
        .ok_or(Error::Invalid(field))
}

// Callers pass fixed-length records checked by range() or fixed-width chunking.
fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}
