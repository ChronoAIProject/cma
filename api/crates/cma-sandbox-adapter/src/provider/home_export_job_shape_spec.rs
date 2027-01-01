verus! {

pub open spec fn export_shape_field_matches(a: ExportShapeField<'_>, b: ExportShapeField<'_>) -> bool {
    match (a, b) {
        (ExportShapeField::UnsupportedPresence(a), ExportShapeField::UnsupportedPresence(b)) => !a && !b,
        (ExportShapeField::Presence(a), ExportShapeField::Presence(b)) => a == b,
        (ExportShapeField::Count(a), ExportShapeField::Count(b)) => a == b,
        (ExportShapeField::Text(a), ExportShapeField::Text(b)) => a@ == b@,
        (ExportShapeField::Flag(a), ExportShapeField::Flag(b)) => a == b,
        (ExportShapeField::Number(a), ExportShapeField::Number(b)) => a == b,
        (ExportShapeField::Unsigned(a), ExportShapeField::Unsigned(b)) => a == b,
        _ => false,
    }
}

pub open spec fn export_shape_matches_rule(
    expected: Seq<ExportShapeField<'_>>, observed: Seq<ExportShapeField<'_>>, equal: bool,
) -> bool {
    equal <==> (expected.len() == observed.len() && forall|i: int| 0 <= i < expected.len()
        ==> export_shape_field_matches(#[trigger] expected[i], observed[i]))
}

pub open spec fn home_claim_mode_tag_rule(mode: HomeClaimMode, tag: u64) -> bool {
    &&& (tag == 0) == (mode is LegacySnapshot)
    &&& (tag == 1) == (mode is NativeVctEmpty)
    &&& (tag == 2) == (mode is NativeVctFullHome)
    &&& tag <= 2
}

}
