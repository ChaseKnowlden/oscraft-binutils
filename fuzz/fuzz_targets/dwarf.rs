#![no_main]

use libfuzzer_sys::fuzz_target;
use oscraft_object::dwarf;

fuzz_target!(|data: &[u8]| {
    // Also feed the bytes as string sections so string-offset forms can
    // exercise their dereference paths without relying on ELF mutation.
    let _ = std::hint::black_box(dwarf::line_tables(data, data, data));
});
