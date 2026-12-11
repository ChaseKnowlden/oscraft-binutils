//! Serializer for little-endian x86-64 ELF objects and static executables.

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
    pub weak: bool,
    pub absolute: bool,
    pub common: bool,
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
    address: u64,
    offset: u64,
    size: u64,
    link: u32,
    info: u32,
    alignment: u64,
    entry_size: u64,
}

impl Object {
    pub fn write(&self) -> Result<Vec<u8>, &'static str> {
        self.serialize(None)
    }

    /// Write a static executable with one virtual address per output section.
    pub fn write_executable(&self, addresses: &[u64], entry: u64) -> Result<Vec<u8>, &'static str> {
        if addresses.len() != self.sections.len()
            || self
                .sections
                .iter()
                .any(|section| !section.relocations.is_empty())
        {
            return Err("invalid executable section layout");
        }
        self.serialize(Some((addresses, entry)))
    }

    fn serialize(&self, executable: Option<(&[u64], u64)>) -> Result<Vec<u8>, &'static str> {
        for section in &self.sections {
            if !section.alignment.is_power_of_two() || section.alignment > 1 << 20 {
                return Err("invalid section alignment");
            }
        }
        let segments = match executable {
            Some((addresses, entry)) => self.segments(addresses, entry)?,
            None => Vec::new(),
        };
        // Map the ELF headers read-only when there is space below the first
        // payload page. Linux uses this mapping to expose AT_PHDR.
        let header_span = (64 + 56 * (segments.len() + 2)).next_multiple_of(4096);
        let headers_address = segments
            .first()
            .and_then(|first| (first.address & !4095).checked_sub(header_span as u64));
        let extra_headers =
            usize::from(executable.is_some()) + usize::from(headers_address.is_some());
        let program_count = u16::try_from(segments.len() + extra_headers)
            .map_err(|_| "too many program headers")?;
        if program_count == u16::MAX {
            return Err("too many program headers");
        }
        let header_length = 64 + 56 * usize::from(program_count);
        let mut file = vec![0; header_length];
        if let Some(address) = headers_address {
            program_header(
                &mut file,
                0,
                1,
                4,
                [
                    0,
                    address,
                    address,
                    header_length as u64,
                    header_length as u64,
                    4096,
                ],
            );
        }
        let mut load_offsets = vec![None; self.sections.len()];
        if let Some((addresses, _)) = executable {
            for (index, segment) in segments.iter().enumerate() {
                let offset = aligned(file.len(), segment.alignment as usize)
                    + (segment.address % segment.alignment) as usize;
                let file_size = usize::try_from(segment.file_end - segment.address)
                    .map_err(|_| "load segment is too large")?;
                let end = offset
                    .checked_add(file_size)
                    .ok_or("load segment is too large")?;
                file.try_reserve(end - file.len())
                    .map_err(|_| "load segment is too large")?;
                file.resize(end, 0);
                for &id in &segment.sections {
                    let displacement = usize::try_from(addresses[id] - segment.address)
                        .map_err(|_| "section offset overflow")?;
                    let start = offset
                        .checked_add(displacement)
                        .ok_or("section offset overflow")?;
                    load_offsets[id] = Some(start);
                    if let Contents::Bytes(bytes) = &self.sections[id].contents {
                        file[start..start + bytes.len()].copy_from_slice(bytes);
                    }
                }
                program_header(
                    &mut file,
                    index + usize::from(headers_address.is_some()),
                    1,
                    segment.flags,
                    [
                        offset as u64,
                        segment.address,
                        segment.address,
                        file_size as u64,
                        segment.memory_end - segment.address,
                        segment.alignment,
                    ],
                );
            }
        }
        if executable.is_some() {
            program_header(
                &mut file,
                usize::from(program_count) - 1,
                0x6474_e551,
                6,
                [0, 0, 0, 0, 0, 16],
            );
        }
        let mut headers = vec![Header::default()];
        let mut section_names = vec![0];
        let mut section_indexes = Vec::with_capacity(self.sections.len());
        for (id, section) in self.sections.iter().enumerate() {
            section_indexes.push(index(headers.len())?);
            let offset =
                load_offsets[id].unwrap_or_else(|| aligned(file.len(), section.alignment as usize));
            let kind = match &section.contents {
                Contents::Bytes(bytes) => {
                    if load_offsets[id].is_none() {
                        file.resize(offset, 0);
                        file.extend(bytes);
                    }
                    1
                }
                Contents::ZeroFill(_) => 8,
            };
            headers.push(Header {
                kind,
                name: add_string(&mut section_names, &section.name)?,
                flags: section.flags,
                address: executable.map_or(0, |(addresses, _)| addresses[id]),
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
                    None if symbol.absolute => 0xfff1,
                    None if symbol.common => 0xfff2,
                    None if global => 0,
                    None => return Err("undefined local symbol"),
                };
                if symbol.kind > 15 {
                    return Err("invalid symbol type");
                }
                symbol_indexes[id] =
                    u32::try_from(symbols.len() / 24).map_err(|_| "too many symbols")?;
                symbols.extend(add_string(&mut symbol_names, &symbol.name)?.to_le_bytes());
                let binding = if symbol.weak { 2 } else { u8::from(global) };
                symbols.extend([(binding << 4) | symbol.kind, 0]);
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
                    1 | 24 => 8,
                    2 | 4 | 10 | 11 => 4,
                    12 | 13 => 2,
                    14 | 15 => 1,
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
        if self
            .sections
            .iter()
            .any(|section| section.flags & 0x20_0000 != 0)
        {
            file[7] = 3; // ELFOSABI_GNU makes SHF_GNU_RETAIN visible to GNU ld.
        }
        if let Some((_, entry)) = executable {
            file[16..18].copy_from_slice(&2u16.to_le_bytes());
            file[24..32].copy_from_slice(&entry.to_le_bytes());
            file[32..40].copy_from_slice(&64u64.to_le_bytes());
            file[54..56].copy_from_slice(&56u16.to_le_bytes());
            file[56..58].copy_from_slice(&program_count.to_le_bytes());
        } else {
            file[16..18].copy_from_slice(&1u16.to_le_bytes());
        }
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
            file.extend(header.address.to_le_bytes());
            file.extend(header.offset.to_le_bytes());
            file.extend(header.size.to_le_bytes());
            file.extend(header.link.to_le_bytes());
            file.extend(header.info.to_le_bytes());
            file.extend(header.alignment.to_le_bytes());
            file.extend(header.entry_size.to_le_bytes());
        }
        Ok(file)
    }

    fn segments(&self, addresses: &[u64], entry: u64) -> Result<Vec<Segment>, &'static str> {
        let mut sections: Vec<_> = self
            .sections
            .iter()
            .enumerate()
            .filter(|(_, section)| section.flags & 2 != 0 && !section.contents.is_empty())
            .collect();
        sections.sort_by_key(|(id, _)| addresses[*id]);
        let mut segments: Vec<Segment> = Vec::new();
        let mut entry_valid = false;
        for (id, section) in sections {
            let address = addresses[id];
            if !address.is_multiple_of(section.alignment) {
                return Err("misaligned output section");
            }
            let end = address
                .checked_add(section.contents.len())
                .ok_or("section address overflow")?;
            let file_backed = matches!(section.contents, Contents::Bytes(_));
            let flags = 4
                | if section.flags & 1 != 0 { 2 } else { 0 }
                | if section.flags & 4 != 0 { 1 } else { 0 };
            entry_valid |= flags & 1 != 0 && file_backed && (address..end).contains(&entry);
            if let Some(segment) = segments.last_mut() {
                if address < segment.memory_end {
                    return Err("overlapping output sections");
                }
                if address / 4096 == (segment.memory_end - 1) / 4096 {
                    segment.flags |= flags;
                    segment.alignment = segment.alignment.max(section.alignment);
                    segment.memory_end = end;
                    if file_backed {
                        segment.file_end = end;
                    }
                    segment.sections.push(id);
                    continue;
                }
            }
            segments.push(Segment {
                address,
                memory_end: end,
                file_end: if file_backed { end } else { address },
                flags,
                alignment: section.alignment.max(4096),
                sections: vec![id],
            });
        }
        if !entry_valid {
            return Err("entry point is outside executable file-backed sections");
        }
        Ok(segments)
    }
}

struct Segment {
    address: u64,
    memory_end: u64,
    file_end: u64,
    flags: u32,
    alignment: u64,
    sections: Vec<usize>,
}

fn program_header(file: &mut [u8], index: usize, kind: u32, flags: u32, fields: [u64; 6]) {
    let header = &mut file[64 + index * 56..64 + (index + 1) * 56];
    header[..4].copy_from_slice(&kind.to_le_bytes());
    header[4..8].copy_from_slice(&flags.to_le_bytes());
    for (field, value) in header[8..].as_chunks_mut::<8>().0.iter_mut().zip(fields) {
        *field = value.to_le_bytes();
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
