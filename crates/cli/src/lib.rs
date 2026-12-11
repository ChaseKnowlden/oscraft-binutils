#![forbid(unsafe_code)]

mod address;
mod assemble;
mod demangle;
mod disasm;
mod dwarf;
mod inspect;
mod link;
mod link_script;
mod produce;
mod rewrite;
mod static_tools;

use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

const ROOT_USAGE: &str = "Usage: oscraft-binutils <readelf|nm|size|objdump|as|ar|ranlib|ld|objcopy|strip|addr2line> [options] FILE...";

pub fn run(tool: Option<&str>) -> ExitCode {
    let mut args = env::args_os().skip(1).peekable();
    let command = match tool.map(OsString::from).or_else(|| args.next()) {
        None => return print(ROOT_USAGE),
        Some(arg) if help(&arg) || arg == "-h" => return print(ROOT_USAGE),
        Some(arg) if version(&arg) => {
            return print(concat!("oscraft-binutils ", env!("CARGO_PKG_VERSION")));
        }
        Some(arg) => arg,
    };
    if command == "addr2line" {
        if args.peek().is_some_and(help) {
            return print(address::USAGE);
        }
        if args.peek().is_some_and(version) {
            return print(concat!("addr2line ", env!("CARGO_PKG_VERSION")));
        }
        return match address::run(args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("addr2line: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if let Some(tool @ ("as" | "ar" | "ranlib" | "ld" | "objcopy" | "strip")) = command.to_str() {
        let static_tool = matches!(tool, "ld" | "objcopy" | "strip");
        if args.peek().is_some_and(help) {
            return print(if static_tool {
                static_tools::usage(tool)
            } else {
                produce::usage(tool)
            });
        }
        if args.peek().is_some_and(version) {
            return print(&format!("{tool} {}", env!("CARGO_PKG_VERSION")));
        }
        let result = if static_tool {
            static_tools::run(tool, args)
        } else {
            produce::run(tool, args)
        };
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{tool}: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let Some((name, usage, flags)) = command.to_str().and_then(command_info) else {
        eprintln!(
            "oscraft-binutils: unknown command {}",
            command.to_string_lossy()
        );
        return ExitCode::from(2);
    };

    if args.peek().is_some_and(help) {
        return print(usage);
    }
    if args.peek().is_some_and(version) {
        return print(&format!("{name} {}", env!("CARGO_PKG_VERSION")));
    }

    let mut options = Vec::new();
    let mut files = Vec::new();
    let mut end_of_options = false;
    while let Some(arg) = args.next() {
        if !end_of_options && name == "objdump" && arg == "-M" {
            if args.next().as_deref() != Some(std::ffi::OsStr::new("intel")) {
                eprintln!("objdump: expected -M intel");
                return ExitCode::from(2);
            }
        } else if !end_of_options && arg == "--" {
            end_of_options = true;
        } else if !end_of_options && arg.as_encoded_bytes().starts_with(b"-") && arg != "-" {
            let letters = match (name, arg.to_str()) {
                ("readelf", Some("--file-header")) => "h",
                ("readelf", Some("--section-headers" | "--sections")) => "S",
                ("readelf", Some("--program-headers" | "--segments")) => "l",
                ("readelf", Some("--symbols" | "--syms")) => "s",
                ("readelf", Some("--relocs")) => "r",
                ("readelf", Some("--all")) => "a",
                ("readelf", Some("-wL" | "--debug-dump=decodedline")) => "L",
                ("nm", Some("--extern-only")) => "g",
                ("nm", Some("--undefined-only")) => "u",
                ("nm", Some("--numeric-sort")) => "n",
                ("nm", Some("--demangle")) => "C",
                ("nm", Some("--dynamic")) => "D",
                ("nm", Some("--print-size")) => "S",
                ("objdump", Some("--file-headers")) => "f",
                ("objdump", Some("--section-headers" | "--headers")) => "h",
                ("objdump", Some("--full-contents")) => "s",
                ("objdump", Some("--disassemble")) => "d",
                (_, Some(short)) if !short.starts_with("--") => &short[1..],
                _ => "",
            };
            if letters.is_empty() || !letters.chars().all(|flag| flags.contains(flag)) {
                eprintln!("{name}: unsupported option {}", arg.to_string_lossy());
                return ExitCode::from(2);
            }
            options.extend(letters.chars());
        } else {
            files.push(arg);
        }
    }

    if files.is_empty() || (matches!(name, "readelf" | "objdump") && options.is_empty()) {
        eprintln!("{usage}");
        return ExitCode::from(2);
    }

    let mut output = io::stdout().lock();
    let mut success = true;
    if name == "size"
        && writeln!(
            output,
            "   text\t   data\t    bss\t    dec\t    hex\tfilename"
        )
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    let multiple = files.len() > 1;
    for file in files {
        let path = Path::new(&file);
        let result = inspect_file(name, path, &options, multiple, &mut output);
        if let Err(error) = result {
            eprintln!("{name}: {}: {error}", path.display());
            success = false;
        }
    }
    if output.flush().is_err() {
        success = false;
    }
    if success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn inspect_file(
    name: &str,
    path: &Path,
    options: &[char],
    multiple: bool,
    output: &mut impl Write,
) -> Result<(), Box<dyn std::error::Error>> {
    let bytes = fs::read(path)?;
    let elf = oscraft_object::elf::Elf::parse(&bytes)?;
    match name {
        "readelf" => inspect::readelf(&elf, path, options, multiple, output),
        "nm" => inspect::nm(&elf, path, options, multiple, output),
        "size" => inspect::size(&elf, path, output),
        "objdump" => inspect::objdump(&elf, path, options, output),
        _ => unreachable!(),
    }
}

fn command_info(name: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match name {
        "readelf" => ("readelf", "Usage: readelf [-hSlsraL] FILE...", "hSlsraL"),
        "nm" => ("nm", "Usage: nm [-gunCDS] FILE...", "gunCDS"),
        "size" => ("size", "Usage: size FILE...", ""),
        "objdump" => (
            "objdump",
            "Usage: objdump [-fhsd] [-M intel] FILE...",
            "fhsd",
        ),
        _ => return None,
    })
}

fn print(message: &str) -> ExitCode {
    if writeln!(io::stdout().lock(), "{message}").is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn help(arg: &OsString) -> bool {
    arg == "--help" || arg == "-H"
}

fn version(arg: &OsString) -> bool {
    arg == "--version" || arg == "-V"
}
