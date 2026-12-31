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
