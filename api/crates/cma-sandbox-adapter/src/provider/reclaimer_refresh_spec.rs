use super::home_export_job_shape::export_shape_matches_rule;

verus! {

pub open spec fn reclaimer_refresh_rule<T>(
    original: ReclaimerIdentity, current: ReclaimerIdentity,
    original_shape: Seq<ExportShapeField>, current_shape: Seq<ExportShapeField>,
    spec_equal: bool, version: T,
    result: Option<T>,
) -> bool {
    &&& (result is Some) <==> (
        original.uid@ == current.uid@
        && original.generation == current.generation
        && export_shape_matches_rule(original_shape, current_shape, true)
        && spec_equal
    )
    &&& (result is Some) ==> result->Some_0 == version
}

}
