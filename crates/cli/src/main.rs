#![forbid(unsafe_code)]

use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    match (args.next().as_deref(), args.next()) {
        (None, None) => print_help(),
        (Some(flag), None) if flag == "--help" || flag == "-h" => print_help(),
        (Some(flag), None) if flag == "--version" || flag == "-V" => {
            println!("oscraft-binutils {}", env!("CARGO_PKG_VERSION"));
        }
        _ => {
            eprintln!("Usage: oscraft-binutils [--help | --version]");
            return ExitCode::from(2);
        }
    }

    ExitCode::SUCCESS
}

fn print_help() {
    println!("Usage: oscraft-binutils [--help | --version]");
}
