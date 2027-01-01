use cma_sandbox_adapter::home_export_job_shape::*;
use vstd::prelude::*;

verus! {

pub fn check_export_shape_fields(a: ExportShapeField<'_>, b: ExportShapeField<'_>) {
    let accepted = export_shape_fields_match(a, b);
    let ghost different = match (a, b) {
        (ExportShapeField::UnsupportedPresence(a), ExportShapeField::UnsupportedPresence(b)) => a || b,
        (ExportShapeField::Presence(a), ExportShapeField::Presence(b)) => a != b,
        (ExportShapeField::Count(a), ExportShapeField::Count(b)) => a != b,
        (ExportShapeField::Text(a), ExportShapeField::Text(b)) => a@ != b@,
        (ExportShapeField::Flag(a), ExportShapeField::Flag(b)) => a != b,
        (ExportShapeField::Number(a), ExportShapeField::Number(b)) => a != b,
        (ExportShapeField::Unsigned(a), ExportShapeField::Unsigned(b)) => a != b,
        _ => true,
    };
    assert(!accepted == different); // checks export_shape_field_matches with home_export_job_shape::check_export_shape_fields in home_export_job_identity::snapshot_export_shape_preserves_typed_fields
    let yes = export_shape_fields_match(ExportShapeField::Flag(true), ExportShapeField::Flag(true));
    let wrong_tag = export_shape_fields_match(ExportShapeField::Flag(true), ExportShapeField::Presence(true));
    let disallowed = export_shape_fields_match(ExportShapeField::UnsupportedPresence(true), ExportShapeField::UnsupportedPresence(true));
    assert(yes && !wrong_tag && !disallowed);
}

pub fn check_export_shapes(expected: &[ExportShapeField<'_>], observed: &[ExportShapeField<'_>]) {
    let accepted = export_shapes_match(expected, observed);
    let ghost disagreement = exists |i: int| 0 <= i < expected@.len() && i < observed@.len()
        && !export_shape_field_matches(#[trigger] expected@[i], observed@[i]);
    assert(!accepted == (expected@.len() != observed@.len() || disagreement)) by { // checks export_shape_matches_rule with home_export_job_shape::check_export_shapes in home_export_job_identity::snapshot_export_shape_preserves_typed_fields
        if expected@.len() == observed@.len() && !disagreement {
            assert(forall |i: int| 0 <= i < expected@.len()
                ==> export_shape_field_matches(#[trigger] expected@[i], observed@[i]));
        }
    }
    let both = [ExportShapeField::Number(7), ExportShapeField::Flag(false)];
    let other = [ExportShapeField::Number(7), ExportShapeField::Flag(true)];
    let same = export_shapes_match(&both, &both);
    let changed = export_shapes_match(&both, &other);
    let shortened = export_shapes_match(&both, &[ExportShapeField::Number(7)]);
    assert(same && !changed && !shortened);
}

pub fn check_home_claim_mode_tag() {
    let legacy = home_claim_mode_tag(HomeClaimMode::LegacySnapshot);
    let empty = home_claim_mode_tag(HomeClaimMode::NativeVctEmpty);
    let full = home_claim_mode_tag(HomeClaimMode::NativeVctFullHome);
    assert(legacy == 0 && empty == 1 && full == 2); // checks home_claim_mode_tag_rule with home_export_job_shape::check_home_claim_mode_tag in home_export_job_identity::snapshot_export_shape_preserves_typed_fields
}

}
