//! Ordinary Unix archives and deterministic GNU archive symbol indexes.

use crate::elf::{Elf, SHT_SYMTAB};

const MAGIC: &[u8] = b"!<arch>\n";
const HEADER_SIZE: usize = 60;

#[derive(Clone, Debug)]
pub struct Member<'a> {
    pub name: &'a [u8],
    pub data: &'a [u8],
    pub mode: u32,
}

pub fn read(bytes: &[u8]) -> Result<Vec<Member<'_>>, &'static str> {
    let mut bytes = bytes
        .strip_prefix(MAGIC)
        .ok_or("expected an ordinary archive")?;
    let mut long_names: Option<&[u8]> = None;
    let mut members = Vec::new();
    while !bytes.is_empty() {
        let header = bytes.get(..HEADER_SIZE).ok_or("truncated archive header")?;
        if &header[58..] != b"`\n" {
            return Err("invalid archive member header");
        }
        let name = trim(&header[..16]);
        let size = number(&header[48..58], 10)?;
        let rest = &bytes[HEADER_SIZE..];
        let data = rest.get(..size).ok_or("truncated archive member")?;
        let padding = size % 2;
        bytes = rest
            .get(size..)
            .and_then(|tail| tail.get(padding..))
            .ok_or("missing archive padding")?;
        if padding != 0 && rest[size] != b'\n' {
            return Err("invalid archive padding");
        }

        if name == b"//" {
            long_names = Some(data);
            continue;
        }
        if matches!(name, b"/" | b"/SYM64/") {
            continue;
        }
        let (name, data) = if let Some(length) = name.strip_prefix(b"#1/") {
            let length = number(length, 10)?;
            let extended = data.get(..length).ok_or("truncated archive member name")?;
            let end = extended
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(extended.len());
            (&extended[..end], &data[length..])
        } else if let Some(offset) = name.strip_prefix(b"/") {
            let names = long_names.ok_or("missing GNU archive string table")?;
            let offset = number(offset, 10)?;
            if offset > 0 && names.get(offset - 1) != Some(&b'\n') {
                return Err("invalid GNU archive name offset");
            }
            let tail = names
                .get(offset..)
                .ok_or("invalid GNU archive name offset")?;
            let end = tail
                .windows(2)
                .position(|pair| pair == b"/\n")
                .ok_or("unterminated GNU archive name")?;
            (&tail[..end], data)
        } else {
            (name.strip_suffix(b"/").unwrap_or(name), data)
        };
        if matches!(
            name,
            b"__.SYMDEF" | b"__.SYMDEF SORTED" | b"__.SYMDEF_64" | b"__.SYMDEF_64 SORTED"
        ) {
            continue;
        }
        validate_name(name)?;
        let mode =
            u32::try_from(number(&header[40..48], 8)?).map_err(|_| "invalid archive mode")?;
        members.push(Member { name, data, mode });
    }
    Ok(members)
}

pub fn write(members: &[Member<'_>], indexed: bool) -> Result<Vec<u8>, String> {
    let mut symbols = Vec::new();
    let mut names = Vec::new();
    let mut positions = Vec::new();
    let mut offsets = Vec::new();
    let mut member_bytes = 0usize;
    for (index, member) in members.iter().enumerate() {
        validate_name(member.name)?;
        offsets.push(member_bytes);
        member_bytes = member_bytes
            .checked_add(HEADER_SIZE + member.data.len() + member.data.len() % 2)
            .ok_or("archive is too large")?;
        if member.name.len() > 15 || member.name.iter().any(|byte| matches!(byte, b' ' | b'/')) {
            positions.push(Some(names.len()));
            names.extend(member.name);
            names.extend(b"/\n");
        } else {
            positions.push(None);
        }
        if indexed {
            collect_symbols(member, index, &mut symbols)?;
        }
    }
    if names.len() % 2 == 1 {
        names.push(b'\n');
    }

    let mut output = MAGIC.to_vec();
    if indexed {
        let count = u32::try_from(symbols.len()).map_err(|_| "too many archive symbols")?;
        let mut index_data = count.to_be_bytes().to_vec();
        let offset_end = 4usize
            .checked_add(
                symbols
                    .len()
                    .checked_mul(4)
                    .ok_or("archive index is too large")?,
            )
            .ok_or("archive index is too large")?;
        index_data.resize(offset_end, 0);
        for (_, name) in &symbols {
            index_data.extend_from_slice(name);
            index_data.push(0);
        }
        if index_data.len() % 2 == 1 {
            index_data.push(0);
        }
        let first_member = MAGIC.len()
            + HEADER_SIZE
            + index_data.len()
            + if names.is_empty() {
                0
            } else {
                HEADER_SIZE + names.len()
            };
        for (field, (member, _)) in index_data[4..offset_end]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(symbols)
        {
            let offset = first_member
                .checked_add(offsets[member])
                .ok_or("archive is too large")?;
            let offset =
                u32::try_from(offset).map_err(|_| "archive requires a 64-bit symbol index")?;
            field.copy_from_slice(&offset.to_be_bytes());
        }
        append(&mut output, b"/", &index_data, 0)?;
    }
    if !names.is_empty() {
        append(&mut output, b"//", &names, 0)?;
    }
    for (member, position) in members.iter().zip(positions) {
        let name = match position {
            Some(position) => format!("/{position}").into_bytes(),
            None => [member.name, b"/"].concat(),
        };
        append(&mut output, &name, member.data, member.mode & 0o7777)?;
    }
    Ok(output)
}

fn collect_symbols<'a>(
    member: &Member<'a>,
    index: usize,
    symbols: &mut Vec<(usize, &'a [u8])>,
) -> Result<(), String> {
    // Ordinary archives may also carry data files or objects for other targets.
    if !member.data.starts_with(b"\x7fELF\x02\x01") || member.data.get(18..20) != Some(&[62, 0]) {
        return Ok(());
    }
    let mut inspect = || -> Result<(), crate::elf::Error> {
        let elf = Elf::parse(member.data)?;
        for section in 0..elf.header.section_count {
            if elf.section(section)?.kind != SHT_SYMTAB {
                continue;
            }
            for symbol in elf.symbols(section)? {
                let symbol = symbol?;
                if matches!(symbol.binding, 1 | 2 | 10)
                    && !symbol.is_undefined()
                    && !symbol.name.is_empty()
                {
                    symbols.push((index, symbol.name));
                }
            }
        }
        Ok(())
    };
    inspect().map_err(|error| format!("{}: {error}", String::from_utf8_lossy(member.name)))
}

fn append(
    output: &mut Vec<u8>,
    name: &[u8],
    contents: &[u8],
    mode: u32,
) -> Result<(), &'static str> {
    let fields = format!(
        "{:<12}{:<6}{:<6}{:<8o}{:<10}`\n",
        0,
        0,
        0,
        mode,
        contents.len()
    );
    if name.len() > 16 || fields.len() != HEADER_SIZE - 16 {
        return Err("archive member header field overflow");
    }
    output.extend(name);
    output.resize(output.len() + 16 - name.len(), b' ');
    output.extend(fields.bytes());
    output.extend(contents);
    if contents.len() % 2 == 1 {
        output.push(b'\n');
    }
    Ok(())
}

fn trim(field: &[u8]) -> &[u8] {
    let end = field
        .iter()
        .rposition(|byte| *byte != b' ')
        .map_or(0, |i| i + 1);
    &field[..end]
}

fn number(field: &[u8], radix: u32) -> Result<usize, &'static str> {
    let value = std::str::from_utf8(trim(field)).map_err(|_| "invalid archive number")?;
    usize::from_str_radix(value.trim_start_matches(' '), radix)
        .map_err(|_| "invalid archive number")
}

fn validate_name(name: &[u8]) -> Result<(), &'static str> {
    if name.is_empty() || name.iter().any(|byte| matches!(byte, 0 | b'\n' | b'\r')) {
        return Err("invalid archive member name");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_long_names_and_odd_member_sizes() {
        let members = [
            Member {
                name: b"odd",
                data: b"abc",
                mode: 0o644,
            },
            Member {
                name: b"member with spaces.o",
                data: b"data",
                mode: 0o755,
            },
        ];
        let encoded = write(&members, true).unwrap();
        let parsed = read(&encoded).unwrap();
        for (actual, expected) in parsed.iter().zip(&members) {
            assert_eq!(
                (actual.name, actual.data, actual.mode),
                (expected.name, expected.data, expected.mode)
            );
        }
        assert_eq!(parsed.len(), members.len());
        assert_eq!(write(&parsed, true).unwrap(), encoded);
        assert!(read(&encoded[..encoded.len() - 1]).is_err());
    }
}
