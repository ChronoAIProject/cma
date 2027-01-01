#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_export_job_shape_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ExportShapeField<'a> {
    UnsupportedPresence(bool),
    Presence(bool),
    Count(usize),
    Text(&'a str),
    Flag(bool),
    Number(i64),
    Unsigned(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures equal == export_shape_field_matches(a, b)))]
pub fn export_shape_fields_match(a: ExportShapeField<'_>, b: ExportShapeField<'_>) -> bool {
    match (a, b) {
        (ExportShapeField::UnsupportedPresence(a), ExportShapeField::UnsupportedPresence(b)) => {
            !a && !b
        }
        (ExportShapeField::Presence(a), ExportShapeField::Presence(b)) => a == b,
        (ExportShapeField::Count(a), ExportShapeField::Count(b)) => a == b,
        (ExportShapeField::Text(a), ExportShapeField::Text(b)) => a == b,
        (ExportShapeField::Flag(a), ExportShapeField::Flag(b)) => a == b,
        (ExportShapeField::Number(a), ExportShapeField::Number(b)) => a == b,
        (ExportShapeField::Unsigned(a), ExportShapeField::Unsigned(b)) => a == b,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures export_shape_matches_rule(expected@, observed@, equal)))]
pub fn export_shapes_match(
    expected: &[ExportShapeField<'_>],
    observed: &[ExportShapeField<'_>],
) -> bool {
    if expected.len() != observed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= expected@.len(),
            expected@.len() == observed@.len(),
            forall|i: int| 0 <= i < index ==> export_shape_field_matches(#[trigger] expected@[i], observed@[i]),
        decreases expected@.len() - index,
    ))]
    while index < expected.len() {
        if !export_shape_fields_match(expected[index], observed[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!export_shape_field_matches(expected@[index as int], observed@[index as int]));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum HomeClaimMode {
    LegacySnapshot,
    NativeVctEmpty,
    NativeVctFullHome,
}

#[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures home_claim_mode_tag_rule(mode, tag)))]
pub fn home_claim_mode_tag(mode: HomeClaimMode) -> u64 {
    match mode {
        HomeClaimMode::LegacySnapshot => 0,
        HomeClaimMode::NativeVctEmpty => 1,
        HomeClaimMode::NativeVctFullHome => 2,
    }
}
