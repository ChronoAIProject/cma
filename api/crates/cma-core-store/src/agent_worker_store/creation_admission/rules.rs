//! Select the stored create admission that belongs to one Agent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// One optional stored flag. Only a boolean is a value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum StoredFlag {
    Missing,
    Value(bool),
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredRequest {
    pub desktop: StoredFlag,
    pub machine_included: StoredFlag,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredAdmission<'a> {
    pub owner: Option<&'a str>,
    pub created_at_ms: Option<i64>,
    pub request: Option<StoredRequest>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedAdmission {
    pub admitted_at_ms: i64,
    pub desktop: Option<bool>,
    pub machine_included: Option<bool>,
}

// Rule — Report the admission time only to its owner, and both flags only when neither is malformed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_admission_rule(owner, stored, result)))]
pub fn select_admission(owner: &str, stored: &StoredAdmission<'_>) -> Option<SelectedAdmission> {
    if stored.owner != Some(owner) {
        return None;
    }
    let admitted_at_ms = stored.created_at_ms?;
    let flags = match stored.request {
        Some(request) => match (request.desktop, request.machine_included) {
            (StoredFlag::Malformed, _) | (_, StoredFlag::Malformed) => None,
            (desktop, machine_included) => Some((
                matches!(desktop, StoredFlag::Value(true)),
                matches!(machine_included, StoredFlag::Value(true)),
            )),
        },
        None => None,
    };
    let (desktop, machine_included) = match flags {
        Some((desktop, machine_included)) => (Some(desktop), Some(machine_included)),
        None => (None, None),
    };
    Some(SelectedAdmission {
        admitted_at_ms,
        desktop,
        machine_included,
    })
}
