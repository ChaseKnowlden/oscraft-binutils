use std::{
    ffi::{OsStr, OsString},
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
};

use oscraft_object::archive::{self, Member};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn usage(tool: &str) -> &'static str {
    match tool {
        "as" => "Usage: as [--64] [-o OBJECT] [FILE|-]",
        "ar" => "Usage: ar [-]OPERATION[csDS] ARCHIVE [FILE...]",
        "ranlib" => "Usage: ranlib [-D] ARCHIVE...",
        _ => unreachable!(),
    }
}

pub fn run(tool: &str, args: impl Iterator<Item = OsString>) -> Result {
    match tool {
        "as" => assemble(args),
        "ar" => ar(args),
        "ranlib" => ranlib(args),
        _ => unreachable!(),
    }
}

fn assemble(args: impl Iterator<Item = OsString>) -> Result {
    let mut args = args;
    let mut output = OsString::from("a.out");
    let mut input = None;
    let mut literal = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--") if !literal => literal = true,
            Some("--64") if !literal => {}
            Some("-o") if !literal => output = args.next().ok_or("-o requires a filename")?,
            Some(option) if !literal && option.starts_with("-o") => output = option[2..].into(),
            _ => {
                if !literal && arg.as_encoded_bytes().starts_with(b"-") && arg != "-" {
                    return Err(format!("unsupported option {}", arg.to_string_lossy()).into());
                }
                if input.replace(arg).is_some() {
                    return Err("expected one assembly input".into());
                }
            }
        }
    }
    let input = input.unwrap_or_else(|| "-".into());
    let path = Path::new(&input);
    let mut source = String::new();
    if input == "-" {
        io::stdin().read_to_string(&mut source)?;
    } else {
        source =
            fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    let object = crate::assemble::assemble(&source)
        .map_err(|error| format!("{}:{error}", path.display()))?;
    let path = Path::new(&output);
    write_atomic(path, &object, None).map_err(|error| format!("{}: {error}", path.display()).into())
}

fn ar(mut args: impl Iterator<Item = OsString>) -> Result {
    let operation = args.next().ok_or(usage("ar"))?;
    let operation = operation.to_str().ok_or("invalid archive operation")?;
    let mut flags = operation.strip_prefix('-').unwrap_or(operation).chars();
    let op = flags.next().ok_or(usage("ar"))?;
    if !matches!(op, 'r' | 'q' | 'd' | 't' | 'x' | 'p' | 's') {
        return Err(format!("unsupported archive operation {op}").into());
    }
    let mut indexed = true;
    let mut quiet_create = false;
    for flag in flags {
        match (op, flag) {
            ('r' | 'q', 'c') => quiet_create = true,
            ('r' | 'q' | 'd', 's') => indexed = true,
            ('r' | 'q' | 'd', 'S') => indexed = false,
            ('r' | 'q' | 'd' | 's', 'D') => {}
            _ => return Err(format!("unsupported archive modifier {flag}").into()),
        }
    }

    let archive = args.next().ok_or("expected an archive path")?;
    let path = Path::new(&archive);
    let files: Vec<_> = args.collect();
    if op == 's' && !files.is_empty() {
        return Err("indexing accepts only an archive path".into());
    }
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound && matches!(op, 'r' | 'q') => {
            if !quiet_create {
                eprintln!("ar: creating {}", path.display());
            }
            b"!<arch>\n".to_vec()
        }
        Err(error) => return Err(format!("{}: {error}", path.display()).into()),
    };
    let mut members =
        archive::read(&bytes).map_err(|error| format!("{}: {error}", path.display()))?;

    if matches!(op, 't' | 'x' | 'p' | 'd') {
        let mut names = files
            .iter()
            .map(|path| basename(path))
            .collect::<Result<Vec<_>>>()?;
        if names.is_empty() && op == 'd' {
            return Ok(());
        }
        for name in &names {
            if !members.iter().any(|member| member.name == *name) {
                return Err(format!(
                    "{}: no member named {}",
                    path.display(),
                    String::from_utf8_lossy(name)
                )
                .into());
            }
        }
        if op == 'd' {
            for name in names {
                let index = members.iter().position(|member| member.name == name);
                if let Some(index) = index {
                    members.remove(index);
                }
            }
        } else {
            let mut stdout = io::stdout().lock();
            let all = names.is_empty();
            let selected = members.iter().filter(|member| {
                if all {
                    return true;
                }
                if let Some(index) = names.iter().position(|name| *name == member.name) {
                    names.remove(index);
                    return true;
                }
                false
            });
            for member in selected {
                match op {
                    't' => {
                        stdout.write_all(member.name)?;
                        stdout.write_all(b"\n")?;
                    }
                    'p' => stdout.write_all(member.data)?,
                    'x' => {
                        let name = OsStr::from_bytes(member.name);
                        if basename(name).ok() != Some(member.name) {
                            return Err(format!(
                                "unsafe archive member name {}",
                                name.to_string_lossy()
                            )
                            .into());
                        }
                        write_atomic(Path::new(name), member.data, Some(member.mode))?;
                    }
                    _ => unreachable!(),
                }
            }
            stdout.flush()?;
            return Ok(());
        }
    }

    let additions = if matches!(op, 'r' | 'q') {
        files
            .iter()
            .map(|file| {
                let path = Path::new(file);
                let name = basename(file)?;
                let bytes =
                    fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
                Ok((name, bytes))
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    for (name, data) in &additions {
        let member = Member {
            name,
            data,
            mode: 0o644,
        };
        if op == 'r'
            && let Some(current) = members.iter_mut().find(|current| current.name == *name)
        {
            *current = member;
        } else {
            members.push(member);
        }
    }
    save_archive(path, &members, indexed)
}

fn ranlib(args: impl Iterator<Item = OsString>) -> Result {
    let mut literal = false;
    let mut archives = 0;
    let mut errors = Vec::new();
    for arg in args {
        if !literal && arg == "--" {
            literal = true;
            continue;
        }
        if !literal && arg == "-D" {
            continue;
        }
        if !literal && arg.as_encoded_bytes().starts_with(b"-") {
            return Err(format!("unsupported option {}", arg.to_string_lossy()).into());
        }
        archives += 1;
        let path = Path::new(&arg);
        let result = (|| -> Result {
            let bytes = fs::read(path)?;
            let members = archive::read(&bytes)?;
            save_archive(path, &members, true)
        })();
        if let Err(error) = result {
            errors.push(format!("{}: {error}", path.display()));
        }
    }
    if archives == 0 {
        return Err(usage("ranlib").into());
    }
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    Ok(())
}

fn basename(path: &OsStr) -> Result<&[u8]> {
    Path::new(path)
        .file_name()
        .map(OsStrExt::as_bytes)
        .filter(|name| !matches!(*name, b"." | b".."))
        .ok_or_else(|| format!("invalid member name {}", path.to_string_lossy()).into())
}

fn save_archive(path: &Path, members: &[Member<'_>], indexed: bool) -> Result {
    let bytes = archive::write(members, indexed)?;
    write_atomic(path, &bytes, None).map_err(|error| format!("{}: {error}", path.display()).into())
}

pub fn write_atomic(path: &Path, contents: &[u8], mode: Option<u32>) -> io::Result<()> {
    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);
    let temporary = loop {
        let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temporary =
            path.with_file_name(format!(".oscraft-binutils-{}-{serial}", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let (temporary, mut file) = temporary;
    let result = (|| {
        file.write_all(contents)?;
        if let Some(mode) = mode {
            file.set_permissions(fs::Permissions::from_mode(mode & 0o777))?;
        }
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
