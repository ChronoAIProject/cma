//! Select the control for a revocation member after its audience has been checked.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("resource_participant_route_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticipantKind {
    Execution,
    Release,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticipantControl<E, R> {
    Execution(E),
    Release(R),
}

// Rule — Permit only the original control of the requested member kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures participant_control_route_rule(control, requested, result)))]
pub fn participant_control_route<E, R>(
    control: &ParticipantControl<E, R>,
    requested: ParticipantKind,
) -> Option<&ParticipantControl<E, R>> {
    match (control, requested) {
        (ParticipantControl::Execution(_), ParticipantKind::Execution)
        | (ParticipantControl::Release(_), ParticipantKind::Release) => Some(control),
        _ => None,
    }
}
