//! DWARF line-table reader for linked x86-64 ELF files.

use crate::elf::Elf;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, &'static str>;

pub struct Row {
    pub address: u64,
    pub end: u64,
    pub path: PathBuf,
    pub line: u64,
}

pub fn lines(elf: &Elf<'_>) -> std::result::Result<Vec<Row>, Box<dyn std::error::Error>> {
    let mut tables = [b"".as_slice(); 3];
    for index in 1..elf.header.section_count {
        let section = elf.section(index)?;
        let id = match section.name {
            b".debug_line" => 0,
            b".debug_line_str" => 1,
            b".debug_str" => 2,
            _ => continue,
        };
        if section.flags & 0x800 != 0 {
            return Err("compressed DWARF line sections are unsupported".into());
        }
        tables[id] = elf.section_data(&section)?;
    }
    if elf.header.file_type == 1 && !tables[0].is_empty() {
        return Err("DWARF line lookup requires a linked ELF file".into());
    }
    Ok(line_tables(tables[0], tables[1], tables[2])?)
}

/// Decode the raw sections that supply a linked ELF's DWARF line tables.
pub fn line_tables(line: &[u8], line_strings: &[u8], debug_strings: &[u8]) -> Result<Vec<Row>> {
    let mut section = Bytes(line);
    let mut rows = Vec::new();
    while !section.0.is_empty() {
        let length = section.uint(4)?;
        let (length, offset_width) = match length {
            0xffff_ffff => (section.uint(8)?, 8),
            0xffff_fff0.. => return Err("invalid DWARF unit length"),
            length => (length, 4),
        };
        let mut unit = section.take(length)?;
        if length == 0 {
            continue;
        }
        parse_unit(
            &mut unit,
            offset_width,
            [line_strings, debug_strings],
            &mut rows,
        )?;
    }
    rows.sort_by_key(|row| row.address);
    Ok(rows)
}

#[derive(Clone)]
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: u64) -> Result<Self> {
        let count = usize::try_from(count).map_err(|_| "DWARF length overflow")?;
        let (head, tail) = self
            .0
            .split_at_checked(count)
            .ok_or("truncated DWARF data")?;
        self.0 = tail;
        Ok(Self(head))
    }

    fn uint(&mut self, count: u64) -> Result<u64> {
        let mut bytes = [0; 8];
        let value = self.take(count)?;
        bytes
            .get_mut(..value.0.len())
            .ok_or("invalid DWARF integer width")?
            .copy_from_slice(value.0);
        Ok(u64::from_le_bytes(bytes))
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.uint(1)? as u8)
    }

    fn leb(&mut self, signed: bool) -> Result<i128> {
        let mut value = 0;
        for shift in (0..70).step_by(7) {
            let byte = self.byte()?;
            value |= i128::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(if signed && byte & 0x40 != 0 {
                    value | (-1i128 << (shift + 7))
                } else {
                    value
                });
            }
        }
        Err("DWARF LEB128 overflow")
    }

    fn uleb(&mut self) -> Result<u64> {
        u64::try_from(self.leb(false)?).map_err(|_| "DWARF unsigned LEB128 overflow")
    }

    fn sleb(&mut self) -> Result<i64> {
        i64::try_from(self.leb(true)?).map_err(|_| "DWARF signed LEB128 overflow")
    }

    fn string(&mut self) -> Result<&'a str> {
        let end = self
            .0
            .iter()
            .position(|byte| *byte == 0)
            .ok_or("unterminated DWARF string")?;
        let bytes = self.take(end as u64 + 1)?.0;
        std::str::from_utf8(&bytes[..end]).map_err(|_| "invalid UTF-8 in DWARF path")
    }
}

struct Header<'a> {
    version: u64,
    address_width: u64,
    minimum: u64,
    line_base: i64,
    line_range: u8,
    opcode_base: u8,
    lengths: &'a [u8],
    directories: Vec<&'a str>,
    files: Vec<(&'a str, u64)>,
}

fn parse_unit<'a>(
    unit: &mut Bytes<'a>,
    offsets: u64,
    strings: [&'a [u8]; 2],
    rows: &mut Vec<Row>,
) -> Result<()> {
    let version = unit.uint(2)?;
    if !(2..=5).contains(&version) {
        return Err("unsupported DWARF line-table version");
    }
    let address_width = if version == 5 {
        let width = unit.uint(1)?;
        if unit.byte()? != 0 || !matches!(width, 4 | 8) {
            return Err("unsupported DWARF address format");
        }
        width
    } else {
        8
    };
    let header_length = unit.uint(offsets)?;
    let mut bytes = unit.take(header_length)?;
    let minimum = bytes.uint(1)?;
    if minimum == 0 || (version >= 4 && bytes.byte()? != 1) {
        return Err("unsupported DWARF operations per instruction");
    }
    bytes.byte()?; // default_is_stmt
    let line_base = bytes.byte()? as i8 as i64;
    let line_range = bytes.byte()?;
    let opcode_base = bytes.byte()?;
    if line_range == 0 || opcode_base == 0 {
        return Err("invalid DWARF opcode parameters");
    }
    let lengths = bytes.take(u64::from(opcode_base - 1))?.0;
    let (directories, files) = if version == 5 {
        let dirs = entries(&mut bytes, offsets, strings)?;
        let files = entries(&mut bytes, offsets, strings)?;
        (dirs.into_iter().map(|(name, _)| name).collect(), files)
    } else {
        let mut dirs = vec![""];
        let mut files = vec![("", 0)];
        loop {
            let dir = bytes.string()?;
            if dir.is_empty() {
                break;
            }
            dirs.push(dir);
        }
        loop {
            let name = bytes.string()?;
            if name.is_empty() {
                break;
            }
            files.push(legacy_file(&mut bytes, name)?);
        }
        (dirs, files)
    };
    let header = Header {
        version,
        address_width,
        minimum,
        line_base,
        line_range,
        opcode_base,
        lengths,
        directories,
        files,
    };
    execute(unit, header, rows)
}

fn legacy_file<'a>(bytes: &mut Bytes<'a>, name: &'a str) -> Result<(&'a str, u64)> {
    let directory = bytes.uleb()?;
    bytes.uleb()?; // timestamp
    bytes.uleb()?; // length
    Ok((name, directory))
}

fn entries<'a>(
    bytes: &mut Bytes<'a>,
    offsets: u64,
    strings: [&'a [u8]; 2],
) -> Result<Vec<(&'a str, u64)>> {
    let mut formats = Vec::new();
    for _ in 0..bytes.byte()? {
        formats.push((bytes.uleb()?, bytes.uleb()?));
    }
    let count = bytes.uleb()?;
    if count > bytes.0.len() as u64 {
        return Err("invalid DWARF table length");
    }
    let mut output = Vec::new();
    for _ in 0..count {
        let mut name = None;
        let mut dir = 0;
        for &(kind, form) in &formats {
            let (value, text) = match form {
                0x08 => (0, Some(bytes.string()?)),
                0x0e | 0x1f => {
                    let offset = usize::try_from(bytes.uint(offsets)?)
                        .map_err(|_| "DWARF string offset overflow")?;
                    let table = strings[usize::from(form == 0x0e)];
                    (
                        0,
                        Some(
                            Bytes(table.get(offset..).ok_or("invalid DWARF string offset")?)
                                .string()?,
                        ),
                    )
                }
                0x0b => (bytes.uint(1)?, None),
                0x05 => (bytes.uint(2)?, None),
                0x06 => (bytes.uint(4)?, None),
                0x07 => (bytes.uint(8)?, None),
                0x0f => (bytes.uleb()?, None),
                0x1e => {
                    bytes.take(16)?;
                    (0, None)
                }
                _ => return Err("unsupported DWARF line-table form"),
            };
            if kind == 1 {
                name = text;
            }
            if kind == 2 {
                dir = value;
            }
        }
        output.push((name.ok_or("missing DWARF path")?, dir));
    }
    Ok(output)
}

fn execute<'a>(unit: &mut Bytes<'a>, mut header: Header<'a>, rows: &mut Vec<Row>) -> Result<()> {
    let (mut address, mut file, mut line) = (0u64, 1u64, 1i64);
    let mut previous = None;
    while !unit.0.is_empty() {
        let opcode = unit.byte()?;
        let mut emit = false;
        let mut end = false;
        let mut advance = 0;
        let mut delta = 0;
        if opcode >= header.opcode_base {
            let adjusted = opcode - header.opcode_base;
            advance = u64::from(adjusted / header.line_range);
            delta = header.line_base + i64::from(adjusted % header.line_range);
            emit = true;
        } else {
            match opcode {
                0 => {
                    let length = unit.uleb()?;
                    let mut ext = unit.take(length)?;
                    match ext.byte()? {
                        1 => {
                            emit = true;
                            end = true;
                        }
                        2 => address = ext.uint(header.address_width)?,
                        3 if header.version < 5 => {
                            let name = ext.string()?;
                            header.files.push(legacy_file(&mut ext, name)?);
                        }
                        _ => {}
                    }
                }
                1 => emit = true,
                2 => advance = unit.uleb()?,
                3 => delta = unit.sleb()?,
                4 => file = unit.uleb()?,
                8 => advance = u64::from((255 - header.opcode_base) / header.line_range),
                9 => {
                    address = address
                        .checked_add(unit.uint(2)?)
                        .ok_or("DWARF address overflow")?
                }
                other => {
                    for _ in 0..header.lengths[(other - 1) as usize] {
                        unit.uleb()?;
                    }
                }
            }
        }
        address = address
            .checked_add(
                advance
                    .checked_mul(header.minimum)
                    .ok_or("DWARF address overflow")?,
            )
            .ok_or("DWARF address overflow")?;
        line = line.checked_add(delta).ok_or("DWARF line overflow")?;
        if emit {
            if let Some((start, previous_file, previous_line)) = previous.take()
                && start < address
                && previous_line > 0
            {
                let &(name, directory) = header
                    .files
                    .get(previous_file as usize)
                    .ok_or("invalid DWARF file index")?;
                let path = if Path::new(name).is_absolute() {
                    PathBuf::from(name)
                } else {
                    Path::new(
                        header
                            .directories
                            .get(directory as usize)
                            .ok_or("invalid DWARF directory index")?,
                    )
                    .join(name)
                };
                rows.push(Row {
                    address: start,
                    end: address,
                    path,
                    line: previous_line as u64,
                });
            }
            if end {
                (address, file, line) = (0, 1, 1);
            } else {
                previous = Some((address, file, line));
            }
        }
    }
    if previous.is_some() {
        return Err("unterminated DWARF line sequence");
    }
    Ok(())
}
