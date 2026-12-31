//! Admission to comparing prior and replacement measured evidence.
use crate::measured_completeness_rules::{
    measured_manifest_scope, MeasuredManifestScope, MeasuredRebuildScope,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_replay_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredRefreshStage<Previous, Frozen> {
    Initial,
    Corrupt,
    Unavailable,
    Compare { previous: Previous, frozen: Frozen },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_refresh_stage_rule(predecessor, previous, complete, frozen, result)
))]
pub fn measured_refresh_stage<Head, Previous, Frozen>(
    predecessor: Option<Head>,
    previous: Option<Previous>,
    complete: bool,
    frozen: Option<Frozen>,
) -> MeasuredRefreshStage<Previous, Frozen> {
    if predecessor.is_none() {
        return MeasuredRefreshStage::Initial;
    }
    let Some(previous) = previous else {
        return MeasuredRefreshStage::Corrupt;
    };
    if !complete {
        return MeasuredRefreshStage::Unavailable;
    }
    match frozen {
        Some(frozen) => MeasuredRefreshStage::Compare { previous, frozen },
        None => MeasuredRefreshStage::Corrupt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredReplayManifest<'a> {
    pub scope: MeasuredManifestScope<'a>,
    pub fact_minute: u64,
    pub issuer: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredReplayTarget<'a> {
    pub scope: MeasuredRebuildScope<'a>,
    pub issuer: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures measured_replay_scope_rule(manifest, target, accepted)
))]
pub fn measured_replay_scope(
    manifest: &MeasuredReplayManifest<'_>,
    target: &MeasuredReplayTarget<'_>,
) -> bool {
    measured_manifest_scope(&manifest.scope, &target.scope)
        && manifest.fact_minute == target.scope.minute
        && manifest.issuer == target.issuer
        && manifest.sandbox == target.sandbox
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasuredRefreshMetric {
    Retained,
    CheckSupport,
    RequireInvalidation,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decision =>
    ensures measured_refresh_metric_rule(old_coverage, new_coverage, old_quantity, new_quantity, decision)
))]
pub fn measured_refresh_metric(
    old_coverage: u128,
    new_coverage: u128,
    old_quantity: Option<&str>,
    new_quantity: Option<&str>,
) -> MeasuredRefreshMetric {
    if new_coverage < old_coverage {
        return MeasuredRefreshMetric::RequireInvalidation;
    }
    match (old_quantity, new_quantity) {
        (None, _) => MeasuredRefreshMetric::Retained,
        (Some(_), None) => MeasuredRefreshMetric::RequireInvalidation,
        (Some(_), Some(_)) => MeasuredRefreshMetric::CheckSupport,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredReplayBinding<'a> {
    pub id: &'a str,
    pub revision: u64,
    pub physical_key: String,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub home: bool,
    pub verified: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(relevant =>
    ensures replay_binding_relevant_rule(binding, sandbox, owner, metric, relevant)
))]
pub fn replay_binding_relevant(
    binding: &MeasuredReplayBinding<'_>,
    sandbox: &str,
    owner: &str,
    metric: usize,
) -> bool {
    binding.verified
        && binding.home == (metric == 2)
        && binding.sandbox == sandbox
        && binding.owner == owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(revokes =>
    ensures replay_binding_revokes_rule(previous, current, revokes)
))]
pub fn replay_binding_revokes(
    previous: &MeasuredReplayBinding<'_>,
    current: &MeasuredReplayBinding<'_>,
) -> bool {
    !current.verified
        && current.revision > previous.revision
        && current.id == previous.id
        && current.physical_key == previous.physical_key
        && current.sandbox == previous.sandbox
        && current.owner == previous.owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(invalidated =>
    ensures measured_bindings_invalidated_rule(previous@, current@, sandbox, owner, metric, invalidated)
))]
pub fn measured_bindings_invalidated(
    previous: &[MeasuredReplayBinding<'_>],
    current: &[MeasuredReplayBinding<'_>],
    sandbox: &str,
    owner: &str,
    metric: usize,
) -> bool {
    let mut found_relevant = false;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= previous.len(),
            found_relevant == (exists |p: int| 0 <= p < i
                && replay_binding_relevant_rule(#[trigger] &previous@[p], sandbox, owner, metric, true)),
            forall |p: int| 0 <= p < i
                && replay_binding_relevant_rule(#[trigger] &previous@[p], sandbox, owner, metric, true)
                ==> replay_has_revocation(&previous@[p], current@, current.len() as int),
        decreases previous.len() - i
    ))]
    while i < previous.len() {
        let retained = &previous[i];
        if replay_binding_relevant(retained, sandbox, owner, metric) {
            found_relevant = true;
            let mut j = 0;
            let mut revoked = false;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant
                    j <= current.len(),
                    revoked == replay_has_revocation(retained, current@, j as int),
                decreases current.len() - j
            ))]
            while j < current.len() && !revoked {
                revoked = replay_binding_revokes(retained, &current[j]);
                j += 1;
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if revoked {
                    let witness = choose |n: int| 0 <= n < j
                        && replay_binding_revokes_rule(retained, #[trigger] &current@[n], true);
                    assert(replay_has_revocation(retained, current@, current.len() as int)) by {
                        assert(0 <= witness < current.len());
                        assert(replay_binding_revokes_rule(retained, &current@[witness], true));
                    }
                }
            }
            if !revoked {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!replay_has_revocation(&previous@[i as int], current@, current.len() as int));
                    assert(replay_binding_relevant_rule(&previous@[i as int], sandbox, owner, metric, true));
                }
                return false;
            }
        }
        i += 1;
    }
    found_relevant
}
