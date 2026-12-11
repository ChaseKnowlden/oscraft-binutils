//! Check the checked-in fixtures without requiring GNU tools on the Rust test host.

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
