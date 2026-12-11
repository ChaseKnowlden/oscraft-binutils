#![no_main]

use libfuzzer_sys::fuzz_target;
use oscraft_object::elf::{Elf, SHT_DYNSYM, SHT_REL, SHT_RELA, SHT_SYMTAB};

fuzz_target!(|data: &[u8]| {
    if let Ok(elf) = Elf::parse(data) {
        for program in elf.programs() {
            std::hint::black_box(program);
        }
        for index in 0..elf.header.section_count {
            if let Ok(section) = elf.section(index) {
                let _ = std::hint::black_box(elf.section_data(&section));
                if matches!(section.kind, SHT_SYMTAB | SHT_DYNSYM)
                    && let Ok(records) = elf.symbols(index)
                {
                    for record in records {
                        let _ = std::hint::black_box(record);
                    }
                }
                if matches!(section.kind, SHT_REL | SHT_RELA)
                    && let Ok(records) = elf.relocations(index)
                {
                    for record in records {
                        let _ = std::hint::black_box(record);
                    }
                }
            }
        }
        let _ = std::hint::black_box(oscraft_object::dwarf::lines(&elf));
    }
});
