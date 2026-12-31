use crate::measured_completeness_rules::measured_manifest_scope_rule;

verus! {

pub open spec fn measured_refresh_stage_rule<Head, Previous, Frozen>(
    predecessor: Option<Head>,
    previous: Option<Previous>,
    complete: bool,
    frozen: Option<Frozen>,
    result: MeasuredRefreshStage<Previous, Frozen>,
) -> bool {
    &&& (result is Initial) == predecessor.is_none()
    &&& (result is Corrupt) == (
        predecessor.is_some() && (previous.is_none() || complete && frozen.is_none())
    )
    &&& (result is Unavailable) == (predecessor.is_some() && previous.is_some() && !complete)
    &&& (result is Compare) == (predecessor.is_some() && previous.is_some() && complete && frozen.is_some())
    &&& match result {
        MeasuredRefreshStage::Compare { previous: retained, frozen: current } =>
            previous == Some(retained) && frozen == Some(current),
        _ => true,
    }
}

pub open spec fn measured_replay_scope_rule(
    manifest: &MeasuredReplayManifest<'_>, target: &MeasuredReplayTarget<'_>, accepted: bool,
) -> bool {
    accepted == (
        measured_manifest_scope_rule(&manifest.scope, &target.scope, true)
            && manifest.fact_minute == target.scope.minute
            && manifest.issuer@ == target.issuer@
            && manifest.sandbox@ == target.sandbox@
    )
}

pub open spec fn measured_refresh_metric_rule(
    old_coverage: u128, new_coverage: u128, old_quantity: Option<&str>, new_quantity: Option<&str>,
    decision: MeasuredRefreshMetric,
) -> bool {
    &&& (decision is Retained) == (new_coverage >= old_coverage && old_quantity.is_none())
    &&& (decision is CheckSupport) == (
        new_coverage >= old_coverage && old_quantity.is_some() && new_quantity.is_some()
    )
    &&& (decision is RequireInvalidation) == (
        new_coverage < old_coverage || old_quantity.is_some() && new_quantity.is_none()
    )
}

}
