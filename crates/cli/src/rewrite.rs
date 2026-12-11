use std::collections::{BTreeMap, BTreeSet};

use oscraft_object::elf::{Elf, SHT_NOBITS, SHT_REL, SHT_RELA, SHT_SYMTAB};

use crate::{link_script, link_script::align};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Strip {
    #[default]
    None,
    Debug,
    All,
}

#[derive(Default)]
pub struct Options {
    pub only: Vec<String>,
    pub remove: Vec<String>,
    pub strip: Strip,
}

impl Options {
    fn selected(&self, name: &str) -> bool {
        (self.only.is_empty()
            || self
                .only
                .iter()
                .any(|pattern| link_script::matches(pattern, name)))
            && !self
                .remove
                .iter()
                .any(|pattern| link_script::matches(pattern, name))
    }

    fn keep(&self, name: &str) -> bool {
        self.selected(name) && (self.strip == Strip::None || !debug_section(name))
    }
}

pub fn binary(bytes: &[u8], options: &Options) -> Result<Vec<u8>> {
    let elf = Elf::parse(bytes)?;
    let mut regions = Vec::new();
    for index in 1..elf.header.section_count {
        let section = elf.section(index)?;
        if section.flags & 2 == 0
            || section.kind == SHT_NOBITS
            || !options.keep(std::str::from_utf8(section.name)?)
        {
            continue;
        }
        let data = elf.section_data(&section)?;
        if data.is_empty() {
            continue;
        }
        let mut address = section.address;
        for program in elf.programs().filter(|program| program.kind == 1) {
            if let Some(displacement) = section.offset.checked_sub(program.offset)
                && displacement
                    .checked_add(section.size)
                    .is_some_and(|end| end <= program.file_size)
                && program.virtual_address.checked_add(displacement) == Some(section.address)
            {
                address = program
                    .physical_address
                    .checked_add(displacement)
                    .ok_or("load address overflow")?;
                break;
            }
        }
        regions.push((address, data));
    }
    regions.sort_by_key(|(address, _)| *address);
    let Some(&(base, _)) = regions.first() else {
        return Ok(Vec::new());
    };
    let mut output = Vec::new();
    for (address, data) in regions {
        let offset = usize::try_from(address - base)?;
        if offset < output.len() {
            return Err(
                "overlapping binary section load addresses; select individual sections with -j"
                    .into(),
            );
        }
        let end = offset
            .checked_add(data.len())
            .ok_or("binary image size overflow")?;
        output.try_reserve(end - output.len())?;
        output.resize(offset, 0);
        output.extend(data);
    }
    Ok(output)
}

pub fn elf(bytes: &[u8], options: &Options) -> Result<Vec<u8>> {
    let elf = Elf::parse(bytes)?;
    if !matches!(elf.header.file_type, 1 | 2) || elf.programs().any(|program| program.kind == 2) {
        return Err("ELF editing supports relocatable objects and static executables".into());
    }
    if (options.only.is_empty() && options.remove.is_empty() && options.strip == Strip::None)
        || elf.header.section_count == 0
    {
        return Ok(bytes.to_vec());
    }

    let sections: Vec<_> = (0..elf.header.section_count)
        .map(|index| elf.section(index))
        .collect::<std::result::Result<_, _>>()?;
    let names_index = elf.header.section_names as usize;
    let mut keep: Vec<_> = sections
        .iter()
        .enumerate()
        .map(|(index, section)| {
            let name = std::str::from_utf8(section.name)?;
            Ok(index == 0
                || index == names_index
                || match section.kind {
                    SHT_SYMTAB => {
                        options.strip != Strip::All
                            && !options
                                .remove
                                .iter()
                                .any(|pattern| link_script::matches(pattern, name))
                    }
                    3 => !options
                        .remove
                        .iter()
                        .any(|pattern| link_script::matches(pattern, name)),
                    SHT_REL | SHT_RELA | 18 => {
                        options.strip != Strip::All
                            && !options
                                .remove
                                .iter()
                                .any(|pattern| link_script::matches(pattern, name))
                    }
                    _ => options.keep(name),
                })
        })
        .collect::<Result<_>>()?;

    // String tables depended on by a removed symbol table can be dropped unless
    // another retained record needs them.
    for (index, section) in sections.iter().enumerate() {
        if section.kind == SHT_SYMTAB
            && !keep[index]
            && section.link as usize != names_index
            && !sections
                .iter()
                .enumerate()
                .any(|(other, candidate)| keep[other] && candidate.link == section.link)
        {
            keep[section.link as usize] = false;
        }
    }
    loop {
        let mut changed = false;
        for (index, section) in sections.iter().enumerate().skip(1) {
            let link_missing =
                section.link != 0 && !keep.get(section.link as usize).copied().unwrap_or(false);
            let target_missing = matches!(section.kind, SHT_REL | SHT_RELA)
                && !keep.get(section.info as usize).copied().unwrap_or(false);
            if keep[index] && (link_missing || target_missing) {
                keep[index] = false;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if keep.iter().all(|&kept| kept) && options.strip == Strip::None {
        return Ok(bytes.to_vec());
    }
    if sections
        .iter()
        .enumerate()
        .any(|(index, section)| keep[index] && matches!(section.kind, 17 | 18))
    {
        return Err(
            "editing retained ELF section groups or extended symbol indexes is unsupported".into(),
        );
    }
    if elf.header.file_type == 2
        && sections
            .iter()
            .enumerate()
            .any(|(index, section)| !keep[index] && section.flags & 2 != 0)
    {
        return Err("cannot remove allocated sections from an ELF executable; use -O binary for a section image".into());
    }

    let mut replacement = BTreeMap::new();
    let mut needed_symbols: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for (index, section) in sections.iter().enumerate() {
        if keep[index] && matches!(section.kind, SHT_REL | SHT_RELA) {
            let needed = needed_symbols.entry(section.link).or_default();
            for relocation in elf.relocations(index as u64)? {
                needed.insert(relocation?.symbol_index);
            }
        }
    }
    for (index, section) in sections.iter().enumerate() {
        if !keep[index] || section.kind != SHT_SYMTAB {
            continue;
        }
        let mut strings = vec![0];
        let mut records = elf.section_data(section)?.to_vec();
        for (id, symbol) in elf.symbols(index as u64)?.enumerate() {
            let symbol = symbol?;
            let record = &mut records[id * 24..(id + 1) * 24];
            let removed_section =
                (1..0xff00).contains(&symbol.section_index) && !keep[symbol.section_index as usize];
            if removed_section || (symbol.kind == 4 && options.strip == Strip::Debug) {
                if needed_symbols
                    .get(&(index as u32))
                    .is_some_and(|needed| needed.contains(&(id as u32)))
                {
                    return Err("retained relocation requires a removed symbol".into());
                }
                // Preserve symbol indexes for retained relocations.
                record.fill(0);
                continue;
            }
            if !symbol.name.is_empty() {
                record[..4].copy_from_slice(&u32::try_from(strings.len())?.to_le_bytes());
                strings.extend(symbol.name);
                strings.push(0);
            }
        }
        let string_index = section.link as usize;
        if string_index == names_index
            || replacement.contains_key(&string_index)
            || sections.iter().enumerate().any(|(other, candidate)| {
                other != index && keep[other] && candidate.link as usize == string_index
            })
        {
            return Err("editing a shared symbol string table is unsupported".into());
        }
        replacement.insert(index, records);
        replacement.insert(string_index, strings);
    }

    let mut preserved_end = 64usize;
    if elf.header.program_count != 0 {
        preserved_end = usize::try_from(elf.header.program_offset + elf.header.program_count * 56)?;
    }
    for program in elf.programs().filter(|program| program.file_size != 0) {
        preserved_end = preserved_end.max(usize::try_from(program.offset + program.file_size)?);
    }
    let mut output = bytes[..preserved_end].to_vec();
    let section_offset = usize::try_from(elf.header.section_offset)?;
    let mut headers = bytes[section_offset..section_offset + sections.len() * 64].to_vec();
    if names_index != 0 {
        if sections
            .iter()
            .enumerate()
            .any(|(index, section)| keep[index] && section.link as usize == names_index)
        {
            return Err("editing a shared section name table is unsupported".into());
        }
        let mut names = vec![0];
        for (index, section) in sections.iter().enumerate().skip(1) {
            if keep[index] && !section.name.is_empty() {
                headers[index * 64..index * 64 + 4]
                    .copy_from_slice(&u32::try_from(names.len())?.to_le_bytes());
                names.extend(section.name);
                names.push(0);
            }
        }
        replacement.insert(names_index, names);
    }
    for (index, section) in sections.iter().enumerate().skip(1) {
        let header = &mut headers[index * 64..(index + 1) * 64];
        let data = elf.section_data(section)?;
        if !keep[index] {
            if !data.is_empty() && section.offset < preserved_end as u64 {
                return Err("removed section overlaps the preserved executable image".into());
            }
            header.fill(0);
            continue;
        }
        if matches!(section.kind, 0 | SHT_NOBITS) {
            continue;
        }
        let replacement = replacement.get(&index);
        if section.offset < preserved_end as u64 && !data.is_empty() {
            if replacement.is_some() {
                return Err("symbol metadata overlaps the preserved executable image".into());
            }
            if section.offset + section.size > preserved_end as u64 {
                return Err("section crosses the preserved executable image".into());
            }
            continue;
        }
        let data = replacement.map_or(data, Vec::as_slice);
        let offset = align(output.len() as u64, section.alignment.max(1))?;
        let offset = usize::try_from(offset)?;
        let end = offset
            .checked_add(data.len())
            .ok_or("ELF section offset overflow")?;
        output.try_reserve(end - output.len())?;
        output.resize(offset, 0);
        output.extend(data);
        header[24..32].copy_from_slice(&(offset as u64).to_le_bytes());
        header[32..40].copy_from_slice(&(data.len() as u64).to_le_bytes());
    }
    let offset = align(output.len() as u64, 8)?;
    output.resize(usize::try_from(offset)?, 0);
    output[40..48].copy_from_slice(&offset.to_le_bytes());
    output.extend(headers);
    Ok(output)
}

fn debug_section(name: &str) -> bool {
    [".debug", ".zdebug", ".stab", ".gnu.linkonce.wi."]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || name == ".gdb_index"
}
