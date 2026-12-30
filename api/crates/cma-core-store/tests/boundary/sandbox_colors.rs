use cma_core_store::sandbox_colors::rules::{
    fresh_palette_assignment, palette_update_confirmed, palette_write, validate_palette_header,
    PaletteHeaderError, PaletteWrite,
};

#[test]
fn palette_revision_uses_the_exact_signed_limit() {
    assert!(matches!(palette_write(0), PaletteWrite::Create { next: 1 }));
    assert!(matches!(
        palette_write(9_223_372_036_854_775_806),
        PaletteWrite::Advance {
            expected: 9_223_372_036_854_775_806,
            next: 9_223_372_036_854_775_807,
        }
    ));
    for invalid in [9_223_372_036_854_775_807, u64::MAX] {
        assert!(matches!(
            palette_write(invalid),
            PaletteWrite::InvalidRevision
        ));
    }
}

#[test]
fn palette_header_reports_the_first_corrupt_field() {
    assert!(matches!(
        validate_palette_header(1, 7, "owner", "owner"),
        Ok(7)
    ));
    assert!(matches!(
        validate_palette_header(2, 0, "wrong", "owner"),
        Err(PaletteHeaderError::Schema)
    ));
    assert!(matches!(
        validate_palette_header(1, 0, "wrong", "owner"),
        Err(PaletteHeaderError::Revision)
    ));
    assert!(matches!(
        validate_palette_header(1, 7, "wrong", "owner"),
        Err(PaletteHeaderError::Owner)
    ));
}

#[test]
fn palette_update_and_assignment_acknowledgements_are_exact() {
    assert!(!palette_update_confirmed(0));
    assert!(palette_update_confirmed(1));
    assert!(palette_update_confirmed(2));
    assert!(fresh_palette_assignment::<u8>(None));
    assert!(!fresh_palette_assignment(Some(&7)));
}
