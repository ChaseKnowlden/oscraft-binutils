#![no_main]

use libfuzzer_sys::fuzz_target;
use oscraft_object::archive;

fuzz_target!(|data: &[u8]| {
    if let Ok(members) = archive::read(data) {
        for member in members {
            std::hint::black_box(member);
        }
    }
});
