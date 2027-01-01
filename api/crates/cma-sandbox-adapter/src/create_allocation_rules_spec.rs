use crate::home_export_job_shape::export_shape_field_matches;

verus! {

pub open spec fn create_finality_identity_rule(
    captured: Seq<ExportShapeField<'_>>,
    requested: Seq<ExportShapeField<'_>>,
    matched: bool,
) -> bool {
    matched <==> (captured.len() == requested.len() && forall|i: int| 0 <= i < captured.len()
        ==> export_shape_field_matches(#[trigger] captured[i], requested[i]))
}

}
