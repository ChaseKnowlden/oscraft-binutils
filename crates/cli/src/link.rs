use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use oscraft_object::{
    archive,
    elf::{Elf, SHT_NOBITS, SHT_REL, SHT_RELA, SHT_SYMTAB},
    relocatable::{Contents, Object, Section, Symbol},
};

use crate::link_script::{self, Command, Script, align};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const ABS: u32 = 0xfff1;
const COMMON: u32 = 0xfff2;

struct Input<'a> {
    path: String,
    elf: Elf<'a>,
    symbols: Vec<oscraft_object::elf::Symbol<'a>>,
    symtab: Option<u64>,
}

impl<'a> Input<'a> {
    fn parse(path: String, bytes: &'a [u8]) -> Result<Self> {
        let elf = Elf::parse(bytes).map_err(|error| format!("{path}: {error}"))?;
        if elf.header.file_type != 1 {
            return Err(format!("{path}: expected an ELF relocatable object").into());
        }
        let mut symtab = None;
        let mut symbols = Vec::new();
        for id in 1..elf.header.section_count {
            if elf.section(id)?.kind == SHT_SYMTAB {
                if symtab.replace(id).is_some() {
                    return Err(format!("{path}: multiple symbol tables").into());
                }
                symbols = elf
                    .symbols(id)?
                    .collect::<std::result::Result<_, _>>()
                    .map_err(|error| format!("{path}: {error}"))?;
            }
        }
        Ok(Self {
            path,
            elf,
            symbols,
            symtab,
        })
    }
}

#[derive(Clone, Copy)]
struct Location {
    section: usize,
    offset: u64,
}

#[derive(Clone, Copy)]
enum Definition {
    Symbol {
        input: usize,
        symbol: usize,
        weak: bool,
    },
    Common {
        size: u64,
        alignment: u64,
    },
}

#[derive(Default)]
struct Link<'a> {
    inputs: Vec<Input<'a>>,
    definitions: BTreeMap<&'a [u8], Definition>,
    unresolved: BTreeSet<&'a [u8]>,
}

impl<'a> Link<'a> {
    fn add(&mut self, input: Input<'a>) -> Result<()> {
        for (id, symbol) in input.symbols.iter().enumerate() {
            if !matches!(symbol.binding, 1 | 2) || symbol.name.is_empty() {
                continue;
            }
            if symbol.is_undefined() {
                if symbol.binding == 1 && !self.definitions.contains_key(symbol.name) {
                    self.unresolved.insert(symbol.name);
                }
                continue;
            }
            let new = if !symbol.extended_section_index && symbol.section_index == COMMON {
                Definition::Common {
                    size: symbol.size,
                    alignment: symbol.value.max(1),
                }
            } else {
                Definition::Symbol {
                    input: self.inputs.len(),
                    symbol: id,
                    weak: symbol.binding == 2,
                }
            };
            let selected = match (self.definitions.get(symbol.name).copied(), new) {
                (None, _) => new,
                (
                    Some(old @ Definition::Symbol { weak: false, .. }),
                    Definition::Common { .. } | Definition::Symbol { weak: true, .. },
                ) => old,
                (
                    Some(Definition::Symbol {
                        input: previous,
                        weak: false,
                        ..
                    }),
                    Definition::Symbol { weak: false, .. },
                ) => {
                    return Err(format!(
                        "{}: duplicate definition of {} (first defined in {})",
                        input.path,
                        display(symbol.name),
                        self.inputs
                            .get(previous)
                            .map_or(input.path.as_str(), |file| file.path.as_str())
                    )
                    .into());
                }
                (
                    Some(old @ Definition::Symbol { weak: true, .. }),
                    Definition::Symbol { weak: true, .. },
                )
                | (Some(old @ Definition::Common { .. }), Definition::Symbol { weak: true, .. }) => {
                    old
                }
                (
                    Some(Definition::Common {
                        size: old_size,
                        alignment: old_alignment,
                    }),
                    Definition::Common { size, alignment },
                ) => Definition::Common {
                    size: size.max(old_size),
                    alignment: alignment.max(old_alignment),
                },
                _ => new,
            };
            self.definitions.insert(symbol.name, selected);
            self.unresolved.remove(symbol.name);
        }
        self.inputs.push(input);
        Ok(())
    }

    fn add_archive(&mut self, path: &str, bytes: &'a [u8]) -> Result<()> {
        let mut candidates = Vec::new();
        for member in archive::read(bytes).map_err(|error| format!("{path}: {error}"))? {
            // Ordinary archives can carry opaque data alongside ELF objects.
            if member.data.starts_with(b"\x7fELF") {
                candidates.push(Some(Input::parse(
                    format!("{path}({})", display(member.name)),
                    member.data,
                )?));
            }
        }
        loop {
            let mut changed = false;
            for candidate in &mut candidates {
                let needed = candidate.as_ref().is_some_and(|input| {
                    input.symbols.iter().any(|symbol| {
                        matches!(symbol.binding, 1 | 2)
                            && !symbol.is_undefined()
                            && self.unresolved.contains(symbol.name)
                    })
                });
                if needed {
                    self.add(candidate.take().unwrap())?;
                    changed = true;
                }
            }
            if !changed {
                return Ok(());
            }
        }
    }
}

struct Output {
    object: Object,
    addresses: Vec<u64>,
    locations: Vec<Vec<Option<Location>>>,
    common: BTreeMap<Vec<u8>, Location>,
}

struct Piece<'a> {
    input: usize,
    index: usize,
    section: oscraft_object::elf::Section<'a>,
    name: &'a str,
}

pub fn link(
    files: &[(String, Vec<u8>)],
    script: &Script,
    entry: Option<&str>,
    base: u64,
) -> Result<Vec<u8>> {
    let entry = entry.or(script.entry.as_deref()).unwrap_or("_start");
    let mut link = Link::default();
    if link_script::integer(entry).is_err() {
        link.unresolved.insert(entry.as_bytes());
    }
    for (path, bytes) in files {
        if bytes.starts_with(b"!<arch>\n") {
            link.add_archive(path, bytes)?;
        } else {
            link.add(Input::parse(path.clone(), bytes)?)?;
        }
    }
    let mut output = layout(&link, script, base)?;
    apply_relocations(&link, &mut output)?;
    let entry = match link_script::integer(entry) {
        Ok(address) => address,
        Err(_) => {
            let definition = link
                .definitions
                .get(entry.as_bytes())
                .ok_or_else(|| format!("undefined entry symbol {entry}"))?;
            definition_value(&link, &output, entry.as_bytes(), *definition)?.0
        }
    };
    for (name, definition) in &link.definitions {
        if let Ok((value, location, size, kind)) =
            definition_value(&link, &output, name, *definition)
        {
            output.object.symbols.push(Symbol {
                name: std::str::from_utf8(name)?.into(),
                section: location.map(|loc| loc.section),
                global: true,
                weak: matches!(definition, Definition::Symbol { weak: true, .. }),
                absolute: location.is_none(),
                value,
                size,
                kind,
            });
        }
    }
    for (input, file) in link.inputs.iter().enumerate() {
        for symbol in &file.symbols {
            if symbol.binding != 0
                || symbol.name.is_empty()
                || matches!(symbol.kind, 3 | 4)
                || symbol.is_undefined()
            {
                continue;
            }
            if let Ok((value, location)) = defined_symbol(&output, input, symbol) {
                output.object.symbols.push(Symbol {
                    name: std::str::from_utf8(symbol.name)?.into(),
                    section: location.map(|loc| loc.section),
                    global: false,
                    weak: false,
                    absolute: location.is_none(),
                    value,
                    size: symbol.size,
                    kind: symbol.kind,
                });
            }
        }
    }
    Ok(output.object.write_executable(&output.addresses, entry)?)
}

fn layout(link: &Link<'_>, script: &Script, base: u64) -> Result<Output> {
    let mut pieces = Vec::new();
    let mut output = Output {
        object: Object::default(),
        addresses: Vec::new(),
        locations: link
            .inputs
            .iter()
            .map(|file| vec![None; file.elf.header.section_count as usize])
            .collect(),
        common: BTreeMap::new(),
    };
    for (input, file) in link.inputs.iter().enumerate() {
        for index in 1..file.elf.header.section_count {
            let section = file.elf.section(index)?;
            if !matches!(section.kind, 1 | 7 | SHT_NOBITS | 0x7000_0001) {
                if section.flags & 2 != 0 && section.size != 0 {
                    return Err(format!(
                        "{}: unsupported allocated section {}",
                        file.path,
                        display(section.name)
                    )
                    .into());
                }
                continue;
            }
            let name = std::str::from_utf8(section.name)?;
            if section.flags & (0x200 | 0x400 | 0x800) != 0 {
                return Err(format!(
                    "{}: unsupported grouped, TLS, or compressed section {name}",
                    file.path
                )
                .into());
            }
            pieces.push(Some(Piece {
                input,
                index: index as usize,
                name,
                section,
            }));
        }
    }

    let mut groups = Vec::new();
    let mut commands = Vec::new();
    for command in &script.commands {
        match command {
            Command::Location(address) => commands.push((groups.len(), address)),
            Command::Output {
                name,
                address,
                patterns,
            } => {
                let mut group = Group {
                    name: name.clone(),
                    address: address.as_ref(),
                    pieces: Vec::new(),
                };
                for pattern in patterns {
                    for piece in &mut pieces {
                        if piece
                            .as_ref()
                            .is_some_and(|piece| link_script::matches(pattern, piece.name))
                        {
                            group.pieces.push(piece.take().unwrap());
                        }
                    }
                }
                if name != "/DISCARD/" {
                    groups.push(group);
                }
            }
        }
    }
    let explicit_count = groups.len();
    let mut orphans = BTreeMap::<_, Vec<_>>::new();
    for piece in pieces.into_iter().flatten() {
        let name = if script.commands.is_empty() {
            [".text", ".rodata", ".data", ".bss"]
                .into_iter()
                .find(|prefix| {
                    piece.name == *prefix
                        || piece
                            .name
                            .strip_prefix(prefix)
                            .is_some_and(|suffix| suffix.starts_with('.'))
                })
                .unwrap_or(piece.name)
        } else {
            piece.name
        };
        orphans.entry(name.to_owned()).or_default().push(piece);
    }
    if !groups.iter().any(|group| group.name == ".bss")
        && link
            .definitions
            .values()
            .any(|def| matches!(def, Definition::Common { .. }))
    {
        orphans.entry(".bss".into()).or_default();
    }
    let mut orphans: Vec<_> = orphans.into_iter().collect();
    orphans.sort_by_key(|(name, _)| match name.as_str() {
        ".text" => 0,
        ".rodata" => 1,
        ".data" => 2,
        ".bss" => 3,
        _ => 4,
    });
    groups.extend(orphans.into_iter().map(|(name, pieces)| Group {
        name,
        address: None,
        pieces,
    }));
    let mut location = base;
    let mut commands = commands.into_iter().peekable();
    for (index, group) in groups.into_iter().enumerate() {
        while commands
            .peek()
            .is_some_and(|(position, _)| *position == index)
        {
            location = commands.next().unwrap().1.resolve(location)?;
        }
        let address = group
            .address
            .map(|address| address.resolve(location))
            .transpose()?;
        let id = output.object.sections.len();
        let Some(mut section) = merge_group(link, &mut output, group, address.unwrap_or(0))? else {
            continue;
        };
        if section.flags & 2 != 0 {
            if let Some(address) = address {
                location = address;
                if address != 0 {
                    section.alignment = section.alignment.min(1u64 << address.trailing_zeros());
                }
            } else {
                if index >= explicit_count && !section.contents.is_empty() {
                    location = align(location, 4096)?;
                }
                location = align(location, section.alignment)?;
            }
            output.addresses.push(location);
            location = location
                .checked_add(section.contents.len())
                .ok_or("output address overflow")?;
        } else {
            output.addresses.push(0);
        }
        debug_assert_eq!(id, output.object.sections.len());
        output.object.sections.push(section);
    }
    Ok(output)
}

struct Group<'a, 's> {
    name: String,
    address: Option<&'s link_script::Address>,
    pieces: Vec<Piece<'a>>,
}

fn merge_group(
    link: &Link<'_>,
    output: &mut Output,
    group: Group<'_, '_>,
    base: u64,
) -> Result<Option<Section>> {
    let id = output.object.sections.len();
    let mut section = Section {
        contents: if group.name == ".bss" {
            Contents::ZeroFill(0)
        } else {
            Contents::Bytes(Vec::new())
        },
        name: group.name,
        alignment: 1,
        flags: 0,
        relocations: Vec::new(),
    };
    let has_bytes = group
        .pieces
        .iter()
        .any(|piece| piece.section.size != 0 && piece.section.kind != SHT_NOBITS);
    let has_nobits = group
        .pieces
        .iter()
        .any(|piece| piece.section.size != 0 && piece.section.kind == SHT_NOBITS);
    if has_bytes && has_nobits {
        return Err(format!("output section {} mixes PROGBITS and NOBITS", section.name).into());
    }
    if has_nobits {
        section.contents = Contents::ZeroFill(0);
    } else if has_bytes {
        section.contents = Contents::Bytes(Vec::new());
    }
    for piece in group.pieces {
        let input = &link.inputs[piece.input];
        let alignment = piece.section.alignment.max(1);
        section.alignment = section.alignment.max(alignment);
        // Merge/string/link-order flags describe input records, not merged output.
        section.flags |= piece.section.flags & 7;
        let offset = align_offset(base, section.contents.len(), alignment)?;
        let end = offset
            .checked_add(piece.section.size)
            .ok_or("output section size overflow")?;
        output.locations[piece.input][piece.index] = Some(Location {
            section: id,
            offset,
        });
        match &mut section.contents {
            Contents::ZeroFill(size) => *size = end,
            Contents::Bytes(bytes) => {
                let offset = usize::try_from(offset)?;
                let end = usize::try_from(end)?;
                bytes.try_reserve(end - bytes.len())?;
                bytes.resize(offset, 0);
                bytes.extend(input.elf.section_data(&piece.section)?);
            }
        }
    }
    if section.name == ".bss" {
        for (name, definition) in &link.definitions {
            if let Definition::Common { size, alignment } = definition {
                let Contents::ZeroFill(length) = &mut section.contents else {
                    return Err("COMMON symbols require a NOBITS .bss".into());
                };
                section.flags |= 3;
                section.alignment = section.alignment.max(*alignment);
                let offset = align_offset(base, *length, *alignment)?;
                *length = offset
                    .checked_add(*size)
                    .ok_or("COMMON symbol size overflow")?;
                output.common.insert(
                    name.to_vec(),
                    Location {
                        section: id,
                        offset,
                    },
                );
            }
        }
    }
    // Empty output groups still carry placements for labels at their boundaries.
    if section.flags == 0
        && section.contents.is_empty()
        && !output
            .locations
            .iter()
            .flatten()
            .any(|location| location.is_some_and(|loc| loc.section == id))
    {
        return Ok(None);
    }
    Ok(Some(section))
}

fn align_offset(base: u64, offset: u64, alignment: u64) -> Result<u64> {
    let address = base.checked_add(offset).ok_or("output address overflow")?;
    Ok(align(address, alignment)? - base)
}

fn definition_value(
    link: &Link<'_>,
    output: &Output,
    name: &[u8],
    definition: Definition,
) -> Result<(u64, Option<Location>, u64, u8)> {
    match definition {
        Definition::Common { size, .. } => {
            let location = *output.common.get(name).ok_or("missing COMMON allocation")?;
            Ok((address(output, location)?, Some(location), size, 1))
        }
        Definition::Symbol { input, symbol, .. } => {
            let symbol = &link.inputs[input].symbols[symbol];
            let (value, location) = defined_symbol(output, input, symbol)?;
            Ok((value, location, symbol.size, symbol.kind))
        }
    }
}

fn defined_symbol(
    output: &Output,
    input: usize,
    symbol: &oscraft_object::elf::Symbol<'_>,
) -> Result<(u64, Option<Location>)> {
    if !symbol.extended_section_index && symbol.section_index == ABS {
        return Ok((symbol.value, None));
    }
    let base = output.locations[input]
        .get(symbol.section_index as usize)
        .copied()
        .flatten()
        .ok_or_else(|| {
            format!(
                "symbol {} refers to a discarded or unsupported section",
                display(symbol.name)
            )
        })?;
    let value = address(output, base)?
        .checked_add(symbol.value)
        .ok_or("symbol address overflow")?;
    Ok((value, Some(base)))
}

fn address(output: &Output, location: Location) -> Result<u64> {
    Ok(output.addresses[location.section]
        .checked_add(location.offset)
        .ok_or("address overflow")?)
}

fn apply_relocations(link: &Link<'_>, output: &mut Output) -> Result<()> {
    for (input, file) in link.inputs.iter().enumerate() {
        for id in 1..file.elf.header.section_count {
            let table = file.elf.section(id)?;
            if !matches!(table.kind, SHT_REL | SHT_RELA) {
                continue;
            }
            let Some(target) = output.locations[input][table.info as usize] else {
                continue;
            };
            if file.symtab != Some(u64::from(table.link)) {
                return Err(format!(
                    "{}: relocation table does not refer to the static symbol table",
                    file.path
                )
                .into());
            }
            let input_section = file.elf.section(u64::from(table.info))?;
            for relocation in file.elf.relocations(id)? {
                let relocation = relocation?;
                if relocation.kind == 0 {
                    continue;
                }
                let symbol = &file.symbols[relocation.symbol_index as usize];
                let value = if symbol.binding == 0 && !symbol.is_undefined() {
                    defined_symbol(output, input, symbol)?.0
                } else if let Some(definition) = link.definitions.get(symbol.name) {
                    definition_value(link, output, symbol.name, *definition)?.0
                } else if relocation.symbol_index == 0 || symbol.binding == 2 {
                    0
                } else {
                    return Err(format!(
                        "{}: undefined reference to {}",
                        file.path,
                        display(symbol.name)
                    )
                    .into());
                };
                let place = address(output, target)?
                    .checked_add(relocation.offset)
                    .ok_or("relocation address overflow")?;
                let (width, signed, relative) = match relocation.kind {
                    1 => (8, false, false),
                    2 | 4 => (4, true, true),
                    10 => (4, false, false),
                    11 => (4, true, false),
                    12 => (2, false, false),
                    13 => (2, true, true),
                    14 => (1, false, false),
                    15 => (1, true, true),
                    24 => (8, true, true),
                    kind => {
                        return Err(
                            format!("{}: unsupported x86-64 relocation {kind}", file.path).into(),
                        );
                    }
                };
                let field =
                    relocation_range(target.offset, relocation.offset, width, input_section.size)?;
                let Contents::Bytes(bytes) = &mut output.object.sections[target.section].contents
                else {
                    return Err(
                        format!("{}: relocation targets a NOBITS section", file.path).into(),
                    );
                };
                let addend = relocation
                    .addend
                    .map_or_else(|| implicit_addend(&bytes[field.clone()]), i128::from);
                let mut relocated =
                    i128::from(value) + addend - if relative { i128::from(place) } else { 0 };
                if relocation.kind == 11
                    && let Ok(bits) = u64::try_from(relocated)
                {
                    relocated = i128::from(bits as i64);
                }
                let bits = width * 8;
                let min = if signed || width == 8 {
                    -(1i128 << (bits - 1))
                } else {
                    0
                };
                let max = (1i128 << if signed { bits - 1 } else { bits }) - 1;
                if !(min..=max).contains(&relocated) {
                    return Err(format!(
                        "{}: relocation {} overflow for {}",
                        file.path,
                        relocation.kind,
                        display(symbol.name)
                    )
                    .into());
                }
                bytes[field].copy_from_slice(&relocated.to_le_bytes()[..width as usize]);
            }
        }
    }
    Ok(())
}

fn relocation_range(base: u64, offset: u64, width: u64, size: u64) -> Result<Range<usize>> {
    if offset.checked_add(width).is_none_or(|last| last > size) {
        return Err("relocation outside input section".into());
    }
    let start = usize::try_from(
        base.checked_add(offset)
            .ok_or("relocation offset overflow")?,
    )?;
    Ok(start
        ..start
            .checked_add(width as usize)
            .ok_or("relocation offset overflow")?)
}

fn implicit_addend(field: &[u8]) -> i128 {
    let fill = if field.last().is_some_and(|byte| byte & 0x80 != 0) {
        0xff
    } else {
        0
    };
    let mut bytes = [fill; 16];
    bytes[..field.len()].copy_from_slice(field);
    i128::from_le_bytes(bytes)
}

fn display(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{assemble, rewrite};

    #[test]
    fn script_places_segments_and_resolves_archive_calls() {
        let first = assemble::assemble(
            ".section .text.entry,\"ax\",@progbits\n.globl boot\nboot: call helper\nret\n",
        )
        .unwrap();
        let second =
            assemble::assemble(".globl helper\nhelper: ret\n.data\n.long 123\n.bss\n.skip 8\n")
                .unwrap();
        let library = archive::write(
            &[archive::Member {
                name: b"helper.o",
                data: &second,
                mode: 0o644,
            }],
            true,
        )
        .unwrap();
        let script = link_script::parse(
            "ENTRY(boot) SECTIONS { . = 0x401000; .text : { *(.text.entry .text) }
             .data ALIGN(4096) : { *(.data) } .bss : { *(.bss) } }",
        )
        .unwrap();
        let image = link(
            &[("boot.o".into(), first), ("lib.a".into(), library)],
            &script,
            None,
            0,
        )
        .unwrap();
        let elf = Elf::parse(&image).unwrap();
        assert_eq!(elf.header.entry, 0x401000);
        let segments: Vec<_> = elf
            .programs()
            .filter(|program| program.kind == 1 && program.offset != 0)
            .collect();
        assert_eq!(segments.len(), 2);
        assert_eq!((segments[0].flags, segments[0].file_size), (5, 7));
        assert_eq!(
            (
                segments[1].flags,
                segments[1].file_size,
                segments[1].memory_size
            ),
            (6, 4, 12)
        );
        for segment in &segments {
            assert_eq!(
                segment.offset % segment.alignment,
                segment.virtual_address % segment.alignment
            );
        }
        let text = rewrite::Options {
            only: vec![".text".into()],
            ..rewrite::Options::default()
        };
        assert_eq!(
            rewrite::binary(&image, &text).unwrap(),
            [0xe8, 1, 0, 0, 0, 0xc3, 0xc3]
        );

        let options = rewrite::Options {
            strip: rewrite::Strip::All,
            ..rewrite::Options::default()
        };
        let stripped = rewrite::elf(&image, &options).unwrap();
        let elf = Elf::parse(&stripped).unwrap();
        assert!(
            (0..elf.header.section_count)
                .all(|index| elf.section(index).unwrap().kind != SHT_SYMTAB)
        );
        assert_eq!(
            rewrite::binary(&stripped, &text).unwrap(),
            rewrite::binary(&image, &text).unwrap()
        );
    }
}
