use std::{ffi::OsString, fs, os::unix::fs::PermissionsExt, path::Path};

use crate::{
    link, link_script,
    produce::write_atomic,
    rewrite::{self, Strip},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn usage(tool: &str) -> &'static str {
    match tool {
        "ld" => {
            "Usage: ld [-static] [-m elf_x86_64] [-T SCRIPT] [-e ENTRY] [-r|--gc-sections] [-L DIR] [-l LIB] [-u SYMBOL] [-o OUTPUT] INPUT..."
        }
        "objcopy" => {
            "Usage: objcopy [-O elf64-x86-64|binary] [-j SECTION] [-R SECTION] [-S|-g] INPUT [OUTPUT]"
        }
        "strip" => "Usage: strip [-s|-g] [-o OUTPUT] FILE...",
        _ => unreachable!(),
    }
}

pub fn run(tool: &str, args: impl Iterator<Item = OsString>) -> Result {
    match tool {
        "ld" => ld(args),
        "objcopy" => objcopy(args),
        "strip" => strip(args),
        _ => unreachable!(),
    }
}

fn ld(mut args: impl Iterator<Item = OsString>) -> Result {
    let mut script = link_script::Script::default();
    let mut entry = None;
    let mut base = 0x401000;
    let mut output = OsString::from("a.out");
    let mut files = Vec::new();
    let mut search = Vec::new();
    let mut forced = Vec::new();
    let mut relocatable = false;
    let mut gc = false;
    let mut literal = false;
    while let Some(arg) = args.next() {
        match arg.to_str().filter(|_| !literal) {
            Some("--") => literal = true,
            Some("-static" | "-Bstatic" | "--static") => {}
            Some("-r" | "--relocatable") => relocatable = true,
            Some("--gc-sections") => gc = true,
            Some("--no-gc-sections") => gc = false,
            Some("-u" | "--undefined") => forced.push(text_arg(&mut args, "-u")?),
            Some(value) if value.starts_with("--undefined=") => forced.push(value[12..].into()),
            Some("-L" | "--library-path") => search.push(next(&mut args, "-L")?),
            Some(value) if value.starts_with("-L") => search.push(value[2..].into()),
            Some("-l" | "--library") => files.push((true, next(&mut args, "-l")?)),
            Some(value) if value.starts_with("-l") => files.push((true, value[2..].into())),
            Some("-m") => {
                if next(&mut args, "-m")? != "elf_x86_64" {
                    return Err("unsupported linker emulation".into());
                }
            }
            Some("-o" | "--output") => output = next(&mut args, "-o")?,
            Some("-e" | "--entry") => entry = Some(text_arg(&mut args, "-e")?),
            Some(value) if value.starts_with("--entry=") => entry = Some(value[8..].into()),
            Some("-T" | "--script") => {
                let path = next(&mut args, "-T")?;
                script = link_script::parse(&fs::read_to_string(&path)?)
                    .map_err(|error| format!("{}: {error}", Path::new(&path).display()))?;
            }
            Some("-Ttext") => base = link_script::integer(&text_arg(&mut args, "-Ttext")?)?,
            Some(value) if value.starts_with("-Ttext=") => {
                base = link_script::integer(&value[7..])?
            }
            Some(value) if value.starts_with('-') => {
                return Err(format!("unsupported linker option {value}").into());
            }
            _ => files.push((false, arg)),
        }
    }
    if files.is_empty() {
        return Err(usage("ld").into());
    }
    if relocatable
        && (gc
            || entry.is_some()
            || script.entry.is_some()
            || !script.commands.is_empty()
            || base != 0x401000)
    {
        return Err("relocatable links do not support scripts, entry addresses, or section garbage collection".into());
    }
    let mut inputs = Vec::new();
    for (library, name) in files {
        let path = if library {
            let name = name.to_str().ok_or("expected a UTF-8 library name")?;
            let archive = name
                .strip_prefix(':')
                .map_or_else(|| format!("lib{name}.a"), str::to_owned);
            search
                .iter()
                .map(|dir| Path::new(dir).join(&archive))
                .find(|path| path.is_file())
                .ok_or_else(|| format!("cannot find -l{name} in the -L directories"))?
                .into_os_string()
        } else {
            name
        };
        inputs.push((Path::new(&path).display().to_string(), read(&path)?));
    }
    let mode = if relocatable {
        link::Mode::Relocatable
    } else if gc {
        link::Mode::GarbageCollect
    } else {
        link::Mode::Executable
    };
    let image = link::link(&inputs, &script, entry.as_deref(), base, mode, &forced)?;
    write_atomic(
        Path::new(&output),
        &image,
        Some(if relocatable { 0o644 } else { 0o755 }),
    )?;
    Ok(())
}

fn objcopy(mut args: impl Iterator<Item = OsString>) -> Result {
    let mut names = Vec::new();
    let mut options = rewrite::Options::default();
    let mut binary = false;
    let mut literal = false;
    while let Some(arg) = args.next() {
        match arg.to_str().filter(|_| !literal) {
            Some("--") => literal = true,
            Some("-O" | "--output-target") => binary = output_format(&text_arg(&mut args, "-O")?)?,
            Some(value) if value.starts_with("--output-target=") => {
                binary = output_format(&value[16..])?
            }
            Some("-j" | "--only-section") => options.only.push(text_arg(&mut args, "-j")?),
            Some(value) if value.starts_with("--only-section=") => {
                options.only.push(value[15..].into())
            }
            Some("-R" | "--remove-section") => options.remove.push(text_arg(&mut args, "-R")?),
            Some(value) if value.starts_with("--remove-section=") => {
                options.remove.push(value[17..].into())
            }
            Some("-S" | "--strip-all") => options.strip = Strip::All,
            Some("-g" | "--strip-debug") if options.strip != Strip::All => {
                options.strip = Strip::Debug
            }
            Some("-g" | "--strip-debug") => {}
            Some(value) if value.starts_with('-') => {
                return Err(format!("unsupported objcopy option {value}").into());
            }
            _ => names.push(arg),
        }
    }
    let (input, output) = match names.as_slice() {
        [input] => (input, input),
        [input, output] => (input, output),
        _ => return Err(usage("objcopy").into()),
    };
    let bytes = read(input)?;
    let output_bytes = if binary {
        rewrite::binary(&bytes, &options)?
    } else {
        rewrite::elf(&bytes, &options)?
    };
    let mode = if binary { 0o644 } else { permissions(input)? };
    write_atomic(Path::new(output), &output_bytes, Some(mode))?;
    Ok(())
}

fn strip(mut args: impl Iterator<Item = OsString>) -> Result {
    let mut names = Vec::new();
    let mut output = None;
    let mut mode = None;
    let mut literal = false;
    while let Some(arg) = args.next() {
        match arg.to_str().filter(|_| !literal) {
            Some("--") => literal = true,
            Some("-s" | "--strip-all") => mode = Some(Strip::All),
            Some("-g" | "-S" | "--strip-debug") if mode != Some(Strip::All) => {
                mode = Some(Strip::Debug)
            }
            Some("-g" | "-S" | "--strip-debug") => {}
            Some("-o") => output = Some(next(&mut args, "-o")?),
            Some(value) if value.starts_with('-') => {
                return Err(format!("unsupported strip option {value}").into());
            }
            _ => names.push(arg),
        }
    }
    if names.is_empty() || (output.is_some() && names.len() != 1) {
        return Err(usage("strip").into());
    }
    let options = rewrite::Options {
        strip: mode.unwrap_or(Strip::All),
        ..rewrite::Options::default()
    };
    let mut errors = Vec::new();
    for input in &names {
        let result = (|| -> Result {
            let output_bytes = rewrite::elf(&read(input)?, &options)?;
            write_atomic(
                Path::new(output.as_ref().unwrap_or(input)),
                &output_bytes,
                Some(permissions(input)?),
            )?;
            Ok(())
        })();
        if let Err(error) = result {
            errors.push(format!("{}: {error}", Path::new(input).display()));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n").into())
    }
}

fn next(args: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<OsString> {
    args.next()
        .ok_or_else(|| format!("{flag} requires an argument").into())
}

fn text_arg(args: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<String> {
    next(args, flag)?
        .into_string()
        .map_err(|_| format!("{flag} requires a UTF-8 argument").into())
}

fn output_format(text: &str) -> Result<bool> {
    match text {
        "binary" => Ok(true),
        "elf64-x86-64" => Ok(false),
        _ => Err(format!("unsupported output target {text}").into()),
    }
}

fn read(path: &OsString) -> Result<Vec<u8>> {
    Ok(fs::read(path).map_err(|error| format!("{}: {error}", Path::new(path).display()))?)
}

fn permissions(path: &OsString) -> Result<u32> {
    Ok(fs::metadata(path)?.permissions().mode() & 0o777)
}
