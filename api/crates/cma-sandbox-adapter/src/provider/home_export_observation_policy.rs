#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_export_observation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ExportLifecycle {
    Pending,
    Exporting,
    Ready,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures export_observation_transition_rule(previous, observed, accepted)))]
pub fn export_observation_transition(previous: ExportLifecycle, observed: ExportLifecycle) -> bool {
    match previous {
        ExportLifecycle::Pending => true,
        ExportLifecycle::Exporting => !matches!(observed, ExportLifecycle::Pending),
        ExportLifecycle::Ready => matches!(observed, ExportLifecycle::Ready | ExportLifecycle::Failed),
        ExportLifecycle::Failed => matches!(observed, ExportLifecycle::Failed),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures export_observation_view_rule(phase, bound_volume, accepted)))]
pub fn export_observation_view_allowed(phase: ExportLifecycle, bound_volume: Option<&str>) -> bool {
    bound_volume.is_some() || matches!(phase, ExportLifecycle::Pending | ExportLifecycle::Failed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExportObservationReceipt<'a> {
    pub request_digest: &'a str,
    pub reference: &'a str,
    pub generation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures export_observation_receipt_rule(expected, observed, matches)))]
pub fn export_observation_receipt_matches(
    expected: ExportObservationReceipt<'_>,
    observed: ExportObservationReceipt<'_>,
) -> bool {
    expected.request_digest == observed.request_digest
        && expected.reference == observed.reference
        && expected.generation == observed.generation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExportCreateRoute<T> {
    Existing(T),
    Missing,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures export_creation_route_rule(existing, route)))]
pub fn export_creation_route<T>(existing: Option<T>) -> ExportCreateRoute<T> {
    match existing {
        Some(pod) => ExportCreateRoute::Existing(pod),
        None => ExportCreateRoute::Missing,
    }
}
