//! Select the original policy and receipt path for authoritative home admission.

use crate::admission::{AdmissionCause, AdmissionCeilings};
use crate::fresh_admission_rules::FreshHomeCapacity;
use crate::home_room_rules::HomeActivation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("global_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeAdmissionOrigin {
    Trigger,
    Lifecycle,
    Manual,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalReservationKind {
    Legacy,
    Reserved,
    Reused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GlobalAdmissionPolicy<'a> {
    Operator(&'a AdmissionCeilings),
    Deployment,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GlobalActivation<E> {
    Legacy,
    Enforce,
    Refuse,
    Driver(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalFenceOrder {
    AfterCount,
    CompleteBeforeCount,
    CompleteAfterCount,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalAdmissionPath {
    Skip,
    CompleteWithoutCount,
    Count { limit: u32, reserve: u32, fence: GlobalFenceOrder },
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures global_activation_read_rule(origin, capacity, read)))]
pub fn global_activation_read(origin: HomeAdmissionOrigin, capacity: FreshHomeCapacity) -> bool {
    matches!(origin, HomeAdmissionOrigin::Trigger) || !matches!(capacity, FreshHomeCapacity::Unlimited)
}

#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures global_activation_rule(activation, path)))]
pub fn global_activation<E>(activation: HomeActivation<E>) -> GlobalActivation<E> {
    match activation {
        HomeActivation::Readable(false) => GlobalActivation::Legacy,
        HomeActivation::Readable(true) => GlobalActivation::Enforce,
        HomeActivation::Unreadable => GlobalActivation::Refuse,
        HomeActivation::Driver(error) => GlobalActivation::Driver(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures global_legacy_limit_rule(deployment, limit)))]
pub fn global_legacy_limit(deployment: u16) -> Option<u64> {
    if deployment == 0 {
        None
    } else {
        Some(u64::from(deployment))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures global_admission_policy_rule(cause, origin, bound, reservation, settings, plan)))]
pub fn global_admission_policy<'a>(
    cause: AdmissionCause,
    origin: HomeAdmissionOrigin,
    bound: bool,
    reservation: GlobalReservationKind,
    settings: &'a Result<AdmissionCeilings, ()>,
) -> GlobalAdmissionPolicy<'a> {
    let mandatory = matches!(cause, AdmissionCause::Fresh) || matches!(origin, HomeAdmissionOrigin::Lifecycle);
    let manual_binding = bound && matches!(origin, HomeAdmissionOrigin::Manual);
    if mandatory {
        return match settings {
            Ok(ceilings) => GlobalAdmissionPolicy::Operator(ceilings),
            Err(()) => GlobalAdmissionPolicy::Refuse,
        };
    }
    if manual_binding || matches!(reservation, GlobalReservationKind::Reused) {
        if let Ok(ceilings) = settings {
            return GlobalAdmissionPolicy::Operator(ceilings);
        }
    }
    GlobalAdmissionPolicy::Deployment
}

#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures global_admission_path_rule(bound, reservation, path)))]
pub fn global_admission_path(
    bound: Option<(u32, u32)>,
    reservation: GlobalReservationKind,
) -> GlobalAdmissionPath {
    let Some((limit, reserve)) = bound else {
        return match reservation {
            GlobalReservationKind::Legacy => GlobalAdmissionPath::Skip,
            GlobalReservationKind::Reserved | GlobalReservationKind::Reused => {
                GlobalAdmissionPath::CompleteWithoutCount
            }
        };
    };
    let fence = match reservation {
        GlobalReservationKind::Legacy => GlobalFenceOrder::AfterCount,
        GlobalReservationKind::Reserved => GlobalFenceOrder::CompleteBeforeCount,
        GlobalReservationKind::Reused => GlobalFenceOrder::CompleteAfterCount,
    };
    GlobalAdmissionPath::Count { limit, reserve, fence }
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures global_public_cohort_read_rule(reserve, bound, read)))]
pub fn global_public_cohort_read(reserve: u32, bound: bool) -> bool {
    reserve > 0 && !bound
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures global_pending_read_rule(cause, origin, bound, reservation, read)))]
pub fn global_pending_read(
    cause: AdmissionCause,
    origin: HomeAdmissionOrigin,
    bound: bool,
    reservation: GlobalReservationKind,
) -> bool {
    matches!(cause, AdmissionCause::Fresh)
        || matches!(origin, HomeAdmissionOrigin::Lifecycle)
        || (bound && matches!(origin, HomeAdmissionOrigin::Manual))
        || !matches!(reservation, GlobalReservationKind::Legacy)
}
