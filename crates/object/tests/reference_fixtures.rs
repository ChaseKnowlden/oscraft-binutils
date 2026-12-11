//! Check the checked-in fixtures without requiring GNU tools on the Rust test host.

use oscraft_object::elf::{Elf, Error, SHT_NOBITS, SHT_RELA};

const START: &[u8] = include_bytes!("../../../fixtures/reference/start.o");
const STATUS: &[u8] = include_bytes!("../../../fixtures/reference/status.o");
const EXECUTABLE: &[u8] = include_bytes!("../../../fixtures/reference/static-executable");
const ARCHIVE: &[u8] = include_bytes!("../../../fixtures/reference/libstatus.a");
const TRUNCATED_ELF: &[u8] = include_bytes!("../../../fixtures/reference/truncated.elf");
const INVALID_SECTION_OFFSET: &[u8] =
    include_bytes!("../../../fixtures/reference/invalid-section-offset.elf");
const TRUNCATED_ARCHIVE: &[u8] = include_bytes!("../../../fixtures/reference/truncated.a");

#[test]
fn elf_fixtures_match_the_target() {
    for (bytes, file_type) in [(START, 1), (STATUS, 1), (EXECUTABLE, 2)] {
        assert_eq!(&bytes[..7], b"\x7fELF\x02\x01\x01");
        assert_eq!(
            u16::from_le_bytes(bytes[16..18].try_into().unwrap()),
            file_type
        );
        assert_eq!(u16::from_le_bytes(bytes[18..20].try_into().unwrap()), 62);
    }
}

#[test]
fn archive_has_a_symbol_index_and_contains_the_status_object() {
    assert_eq!(&ARCHIVE[..8], b"!<arch>\n");
    assert_eq!(&ARCHIVE[8..24], b"/               ");
    assert!(ARCHIVE.windows(STATUS.len()).any(|bytes| bytes == STATUS));
}

#[test]
fn malformed_fixtures_preserve_the_intended_damage() {
    assert_eq!(TRUNCATED_ELF, &START[..16]);
    assert_eq!(TRUNCATED_ARCHIVE, &ARCHIVE[..16]);
    assert_eq!(&INVALID_SECTION_OFFSET[..40], &START[..40]);
    assert_eq!(&INVALID_SECTION_OFFSET[40..48], &[0xff; 8]);
    assert_eq!(&INVALID_SECTION_OFFSET[48..], &START[48..]);
}

#[test]
fn reader_decodes_gnu_fixture_records() {
    let object = Elf::parse(START).unwrap();
    assert_eq!(object.header.file_type, 1);
    assert_eq!(object.programs().count(), 0);

    let sections: Vec<_> = (0..object.header.section_count)
        .map(|index| object.section(index).unwrap())
        .collect();
    let (index, relocations) = sections
        .iter()
        .enumerate()
        .find(|(_, section)| section.kind == SHT_RELA)
        .unwrap();
    let relocation = object
        .relocations(index as u64)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(
        (relocation.offset, relocation.kind, relocation.addend),
        (1, 4, Some(-4))
    );
    let symbol = object
        .symbols(u64::from(relocations.link))
        .unwrap()
        .nth(relocation.symbol_index as usize)
        .unwrap()
        .unwrap();
    assert_eq!(
        (symbol.name, symbol.section_index),
        (b"exit_status".as_slice(), 0)
    );

    let status = Elf::parse(STATUS).unwrap();
    let bss = (0..status.header.section_count)
        .map(|index| status.section(index).unwrap())
        .find(|section| section.kind == SHT_NOBITS)
        .unwrap();
    assert_eq!(bss.size, 8);
    assert!(status.section_data(&bss).unwrap().is_empty());

    let executable = Elf::parse(EXECUTABLE).unwrap();
    assert_eq!(executable.header.file_type, 2);
    assert!(executable.programs().any(|p| {
        p.kind == 1
            && p.flags & 1 != 0
            && executable
                .header
                .entry
                .checked_sub(p.virtual_address)
                .is_some_and(|offset| offset < p.file_size)
    }));
}

#[test]
fn reader_handles_sectionless_and_extended_numbering() {
    let mut sectionless = EXECUTABLE.to_vec();
    sectionless[40..48].fill(0);
    sectionless[58..64].fill(0);
    let executable = Elf::parse(&sectionless).unwrap();
    assert_eq!(executable.header.section_count, 0);
    assert!(executable.programs().count() > 0);

    let mut extended = START.to_vec();
    let original = Elf::parse(START).unwrap();
    let zero = original.header.section_offset as usize;
    extended[60..62].fill(0);
    extended[62..64].fill(0xff);
    extended[zero + 32..zero + 40].copy_from_slice(&original.header.section_count.to_le_bytes());
    extended[zero + 40..zero + 44]
        .copy_from_slice(&(original.header.section_names as u32).to_le_bytes());
    let object = Elf::parse(&extended).unwrap();
    assert_eq!(object.header.section_count, original.header.section_count);
    assert_eq!(object.section(1).unwrap().name, b".text");
}

#[test]
fn reader_rejects_invalid_ranges_and_unsupported_targets() {
    assert!(matches!(
        Elf::parse(TRUNCATED_ELF),
        Err(Error::Invalid("header"))
    ));
    assert!(Elf::parse(INVALID_SECTION_OFFSET).is_err());
    for end in 0..START.len() {
        assert!(
            Elf::parse(&START[..end]).is_err(),
            "accepted prefix of length {end}"
        );
    }

    for (offset, byte) in [(4, 1), (5, 2), (18, 183)] {
        let mut bytes = START.to_vec();
        bytes[offset] = byte;
        assert!(matches!(Elf::parse(&bytes), Err(Error::Unsupported(_))));
    }
}

#[test]
fn reader_rejects_out_of_range_symbol_and_relocation_records() {
    let original = Elf::parse(START).unwrap();
    let (rel_index, rel) = (0..original.header.section_count)
        .map(|index| (index, original.section(index).unwrap()))
        .find(|(_, section)| section.kind == SHT_RELA)
        .unwrap();
    let symbols = original.section(u64::from(rel.link)).unwrap();
    let mut bytes = START.to_vec();

    // Make the relocation's symbol index larger than the linked symbol table.
    let offset = rel.offset as usize + 12;
    bytes[offset..offset + 4].fill(0xff);
    let object = Elf::parse(&bytes).unwrap();
    assert!(
        object
            .relocations(rel_index)
            .unwrap()
            .next()
            .unwrap()
            .is_err()
    );

    // Point the first non-null symbol past the linked string table.
    let offset = symbols.offset as usize + 24;
    bytes[offset..offset + 4].fill(0xff);
    let object = Elf::parse(&bytes).unwrap();
    assert!(
        object
            .symbols(u64::from(rel.link))
            .unwrap()
            .nth(1)
            .unwrap()
            .is_err()
    );
}
