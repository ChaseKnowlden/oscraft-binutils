use std::{
    ffi::OsString,
    fs,
    io::{self, BufRead, Write},
    path::PathBuf,
};

use oscraft_object::elf::{Elf, SHT_DYNSYM, SHT_SYMTAB};

pub const USAGE: &str = "Usage: addr2line [-fCs] [-e FILE] [ADDRESS...]";

pub fn run(mut args: impl Iterator<Item = OsString>) -> Result<(), Box<dyn std::error::Error>> {
    let mut file = PathBuf::from("a.out");
    let mut functions = false;
    let mut demangle = false;
    let mut basename = false;
    let mut addresses = Vec::new();
    let mut options = true;
    while let Some(arg) = args.next() {
        let value = arg.to_str().ok_or("expected UTF-8 option or address")?;
        match (options, value) {
            (true, "--") => options = false,
            (true, "-e" | "--exe") => {
                file = args.next().ok_or("expected executable filename")?.into()
            }
            (true, "--functions") => functions = true,
            (true, "--demangle") => demangle = true,
            (true, "--basenames") => basename = true,
            (true, opts) if opts.starts_with('-') => {
                for flag in opts[1..].chars() {
                    match flag {
                        'f' => functions = true,
                        'C' => demangle = true,
                        's' => basename = true,
                        _ => return Err(format!("unsupported addr2line flag {flag}").into()),
                    }
                }
            }
            _ => addresses.push(value.to_owned()),
        }
    }
    let bytes = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    let elf = Elf::parse(&bytes)?;
    let lines = oscraft_object::dwarf::lines(&elf)?;
    let mut symbols = Vec::new();
    if functions {
        for index in 1..elf.header.section_count {
            if matches!(elf.section(index)?.kind, SHT_SYMTAB | SHT_DYNSYM) {
                for symbol in elf.symbols(index)? {
                    let symbol = symbol?;
                    if symbol.kind == 2 && !symbol.is_undefined() {
                        symbols.push(symbol);
                    }
                }
            }
        }
    }
    let mut out = io::stdout().lock();
    let mut show = |value: &str| -> Result<(), Box<dyn std::error::Error>> {
        let value = value.trim();
        let address =
            u64::from_str_radix(value.trim_start_matches("0x").trim_start_matches("0X"), 16)?;
        if functions {
            let symbol = symbols
                .iter()
                .filter(|symbol| {
                    address == symbol.value
                        || address
                            .checked_sub(symbol.value)
                            .is_some_and(|offset| offset < symbol.size)
                })
                .max_by_key(|symbol| symbol.value);
            let name = symbol.map_or_else(
                || "??".into(),
                |symbol| String::from_utf8_lossy(symbol.name),
            );
            writeln!(
                out,
                "{}",
                if demangle {
                    crate::demangle::name(&name)
                } else {
                    name.into_owned()
                }
            )?;
        }
        let index = lines.partition_point(|row| row.address <= address);
        if let Some(row) = lines[..index].iter().rev().find(|row| address < row.end) {
            let path = if basename {
                row.path
                    .file_name()
                    .map_or_else(|| row.path.as_path(), std::path::Path::new)
            } else {
                &row.path
            };
            writeln!(out, "{}:{}", path.display(), row.line)?;
        } else {
            writeln!(out, "??:0")?;
        }
        Ok(())
    };
    if addresses.is_empty() {
        for line in io::stdin().lock().lines() {
            show(&line?)?;
        }
    } else {
        for address in addresses {
            show(&address)?;
        }
    }
    out.flush()?;
    Ok(())
}
