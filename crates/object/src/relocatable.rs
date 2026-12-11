//! Serializer for little-endian x86-64 ELF relocatable objects.

#[derive(Default)]
pub struct Object {
    pub sections: Vec<Section>,
    pub symbols: Vec<Symbol>,
}

pub struct Section {
    pub name: String,
    pub flags: u64,
    pub alignment: u64,
    pub contents: Contents,
    pub relocations: Vec<Relocation>,
}

pub enum Contents {
    Bytes(Vec<u8>),
    ZeroFill(u64),
}

impl Contents {
    pub fn len(&self) -> u64 {
        match self {
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::ZeroFill(size) => *size,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub struct Symbol {
    pub name: String,
    pub section: Option<usize>,
    pub global: bool,
    pub kind: u8,
    pub value: u64,
    pub size: u64,
}

pub struct Relocation {
    pub offset: u64,
    pub symbol: usize,
    pub kind: u32,
    pub addend: i64,
}

#[derive(Default)]
struct Header {
    name: u32,
    kind: u32,
    flags: u64,
    offset: u64,
    size: u64,
    link: u32,
    info: u32,
    alignment: u64,
    entry_size: u64,
}

impl Object {
    pub fn write(&self) -> Result<Vec<u8>, &'static str> {
        let mut file = vec![0; 64];
        let mut headers = vec![Header::default()];
        let mut section_names = vec![0];
        let mut section_indexes = Vec::with_capacity(self.sections.len());
        for section in &self.sections {
            if !section.alignment.is_power_of_two() || section.alignment > 1 << 20 {
                return Err("invalid section alignment");
            }
            section_indexes.push(index(headers.len())?);
            let offset = aligned(file.len(), section.alignment as usize);
            let kind = match &section.contents {
                Contents::Bytes(bytes) => {
                    file.resize(offset, 0);
                    file.extend(bytes);
                    1
                }
                Contents::ZeroFill(_) => 8,
            };
            headers.push(Header {
                kind,
                name: add_string(&mut section_names, &section.name)?,
                flags: section.flags,
                offset: offset as u64,
                size: section.contents.len(),
                alignment: section.alignment,
                ..Header::default()
            });
        }

        let mut symbol_names = vec![0];
        let mut symbols = vec![0; 24];
        let mut symbol_indexes = vec![0; self.symbols.len()];
        let mut first_global = 0;
        for global in [false, true] {
            if global {
                first_global = u32::try_from(symbols.len() / 24).map_err(|_| "too many symbols")?;
            }
            for (id, symbol) in self
                .symbols
                .iter()
                .enumerate()
                .filter(|(_, s)| s.global == global)
            {
                let section = match symbol.section {
                    Some(section) => *section_indexes
                        .get(section)
                        .ok_or("invalid symbol section")?,
                    None if global => 0,
                    None => return Err("undefined local symbol"),
                };
                if symbol.kind > 15 {
                    return Err("invalid symbol type");
                }
                symbol_indexes[id] =
                    u32::try_from(symbols.len() / 24).map_err(|_| "too many symbols")?;
                symbols.extend(add_string(&mut symbol_names, &symbol.name)?.to_le_bytes());
                symbols.extend([(u8::from(global) << 4) | symbol.kind, 0]);
                symbols.extend(section.to_le_bytes());
                symbols.extend(symbol.value.to_le_bytes());
                symbols.extend(symbol.size.to_le_bytes());
            }
        }

        let symtab = u32::from(index(headers.len())?);
        headers.push(append(
            &mut file,
            &symbols,
            Header {
                kind: 2,
                name: add_string(&mut section_names, ".symtab")?,
                alignment: 8,
                entry_size: 24,
                link: symtab + 1,
                info: first_global,
                ..Header::default()
            },
        ));
        headers.push(append(
            &mut file,
            &symbol_names,
            Header {
                kind: 3,
                name: add_string(&mut section_names, ".strtab")?,
                alignment: 1,
                ..Header::default()
            },
        ));

        for (id, section) in self.sections.iter().enumerate() {
            if section.relocations.is_empty() {
                continue;
            }
            let Contents::Bytes(bytes) = &section.contents else {
                return Err("relocations require file-backed sections");
            };
            let mut records = Vec::new();
            for relocation in &section.relocations {
                let width = match relocation.kind {
                    1 => 8,
                    2 | 4 | 10 | 11 => 4,
                    _ => return Err("unsupported relocation type"),
                };
                if relocation
                    .offset
                    .checked_add(width)
                    .is_none_or(|end| end > bytes.len() as u64)
                {
                    return Err("relocation outside section");
                }
                let symbol = *symbol_indexes
                    .get(relocation.symbol)
                    .ok_or("invalid relocation symbol")?;
                let info = (u64::from(symbol) << 32) | u64::from(relocation.kind);
                records.extend(relocation.offset.to_le_bytes());
                records.extend(info.to_le_bytes());
                records.extend(relocation.addend.to_le_bytes());
            }
            headers.push(append(
                &mut file,
                &records,
                Header {
                    kind: 4,
                    name: add_string(&mut section_names, &format!(".rela{}", section.name))?,
                    flags: 0x40,
                    link: symtab,
                    info: u32::from(section_indexes[id]),
                    alignment: 8,
                    entry_size: 24,
                    ..Header::default()
                },
            ));
        }

        let shstrtab = index(headers.len())?;
        let name = add_string(&mut section_names, ".shstrtab")?;
        headers.push(append(
            &mut file,
            &section_names,
            Header {
                kind: 3,
                name,
                alignment: 1,
                ..Header::default()
            },
        ));

        let section_offset = aligned(file.len(), 8);
        let count = index(headers.len())?;
        file.resize(section_offset, 0);
        file[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        file[16..18].copy_from_slice(&1u16.to_le_bytes());
        file[18..20].copy_from_slice(&62u16.to_le_bytes());
        file[20..24].copy_from_slice(&1u32.to_le_bytes());
        file[40..48].copy_from_slice(&(section_offset as u64).to_le_bytes());
        file[52..54].copy_from_slice(&64u16.to_le_bytes());
        file[58..60].copy_from_slice(&64u16.to_le_bytes());
        file[60..62].copy_from_slice(&count.to_le_bytes());
        file[62..64].copy_from_slice(&shstrtab.to_le_bytes());
        for header in headers {
            file.extend(header.name.to_le_bytes());
            file.extend(header.kind.to_le_bytes());
            file.extend(header.flags.to_le_bytes());
            file.extend(0u64.to_le_bytes()); // sh_addr
            file.extend(header.offset.to_le_bytes());
            file.extend(header.size.to_le_bytes());
            file.extend(header.link.to_le_bytes());
            file.extend(header.info.to_le_bytes());
            file.extend(header.alignment.to_le_bytes());
            file.extend(header.entry_size.to_le_bytes());
        }
        Ok(file)
    }
}

fn index(value: usize) -> Result<u16, &'static str> {
    if value >= 0xff00 {
        return Err("too many ELF sections");
    }
    Ok(value as u16)
}

fn aligned(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

fn append(file: &mut Vec<u8>, data: &[u8], mut header: Header) -> Header {
    let offset = aligned(file.len(), header.alignment as usize);
    file.resize(offset, 0);
    file.extend(data);
    header.offset = offset as u64;
    header.size = data.len() as u64;
    header
}

fn add_string(table: &mut Vec<u8>, name: &str) -> Result<u32, &'static str> {
    if name.as_bytes().contains(&0) {
        return Err("invalid ELF string");
    }
    if name.is_empty() {
        return Ok(0);
    }
    let offset = u32::try_from(table.len()).map_err(|_| "ELF string table too large")?;
    table.extend(name.bytes());
    table.push(0);
    Ok(offset)
}
