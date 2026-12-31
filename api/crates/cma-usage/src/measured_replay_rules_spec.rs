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

pub open spec fn replay_binding_relevant_rule(
    binding: &MeasuredReplayBinding<'_>, sandbox: &str, owner: &str, metric: usize, relevant: bool,
) -> bool {
    relevant == (binding.verified && binding.home == (metric == 2)
        && binding.sandbox@ == sandbox@ && binding.owner@ == owner@)
}

pub open spec fn replay_binding_revokes_rule(
    previous: &MeasuredReplayBinding<'_>, current: &MeasuredReplayBinding<'_>, revokes: bool,
) -> bool {
    revokes == (!current.verified && previous.revision < current.revision
        && previous.id@ == current.id@ && previous.physical_key@ == current.physical_key@
        && previous.sandbox@ == current.sandbox@ && previous.owner@ == current.owner@)
}

pub open spec fn replay_has_revocation(
    binding: &MeasuredReplayBinding<'_>, current: Seq<MeasuredReplayBinding<'_>>, end: int,
) -> bool {
    exists |i: int| 0 <= i < end && replay_binding_revokes_rule(binding, #[trigger] &current[i], true)
}

pub open spec fn measured_bindings_invalidated_rule(
    previous: Seq<MeasuredReplayBinding<'_>>, current: Seq<MeasuredReplayBinding<'_>>,
    sandbox: &str, owner: &str, metric: usize, invalidated: bool,
) -> bool {
    let has_relevant = exists |i: int| 0 <= i < previous.len()
        && replay_binding_relevant_rule(#[trigger] &previous[i], sandbox, owner, metric, true);
    let missing_revocation = exists |i: int| 0 <= i < previous.len()
        && replay_binding_relevant_rule(#[trigger] &previous[i], sandbox, owner, metric, true)
        && !replay_has_revocation(&previous[i], current, current.len() as int);
    invalidated == (has_relevant && !missing_revocation)
}

}
