#![forbid(unsafe_code)]

fn main() -> std::process::ExitCode {
    oscraft_binutils::run(Some("addr2line"))
}
