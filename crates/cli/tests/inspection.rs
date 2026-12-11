use std::{path::Path, process::Command};

fn fixtures() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/reference"
    ))
}

#[test]
fn command_entry_points_read_reference_files() {
    for (binary, flags, expected) in [
        (env!("CARGO_BIN_EXE_readelf"), "-a", "R_X86_64_PLT32"),
        (env!("CARGO_BIN_EXE_nm"), "-u", "U exit_status"),
        (env!("CARGO_BIN_EXE_size"), "--", "14"),
        (
            env!("CARGO_BIN_EXE_objdump"),
            "-fhs",
            "Contents of section .text:",
        ),
    ] {
        let output = Command::new(binary)
            .current_dir(fixtures())
            .args([flags, "start.o"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output.stderr);
        assert!(String::from_utf8(output.stdout).unwrap().contains(expected));
    }
}

#[test]
fn invalid_files_report_errors_and_later_operands_are_processed() {
    for (tool, flag) in [
        ("readelf", "-a"),
        ("nm", "-g"),
        ("size", "--"),
        ("objdump", "-fhs"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_oscraft-binutils"))
            .current_dir(fixtures())
            .args([
                tool,
                flag,
                "truncated.elf",
                "invalid-section-offset.elf",
                "start.o",
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(&format!("{tool}: truncated.elf: invalid")));
        assert!(stderr.contains(&format!("{tool}: invalid-section-offset.elf: invalid")));
        assert!(
            String::from_utf8(output.stdout)
                .unwrap()
                .contains("start.o")
        );
    }
}
