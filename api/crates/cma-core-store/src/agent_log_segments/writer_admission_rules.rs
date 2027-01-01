//! Exact lookup and gate plans for immutable publication admission.

use crate::{
    agent_log_reader_rules::pending_worker_key,
    agent_log_storage::publication_admission::{
        rules::{AdmissionKind, GateName, GateProof},
        ADMISSIONS,
    },
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("writer_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmissionEntry {
    Ordinary(AdmissionKind),
    PendingWorker,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryFence {
    Skip,
    FenceOnly(GateName),
    FenceAndStore(GateName),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmissionPlan {
    pub kind: AdmissionKind,
    pub writer: GateName,
    pub recovery: RecoveryFence,
    pub permit_existing: bool,
    pub format: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures writer_admission_plan_rule(key, entry, plan)))]
pub fn admission_plan(key: &str, entry: AdmissionEntry) -> Option<AdmissionPlan> {
    let reserved = pending_worker_key(key);
    let (kind, recovery, permit_existing) = match entry {
        AdmissionEntry::Ordinary(kind) if !reserved => {
            let recovery = if matches!(kind, AdmissionKind::CapacityRecovery) {
                RecoveryFence::FenceAndStore(GateName::CapacityRecovery)
            } else {
                RecoveryFence::Skip
            };
            (kind, recovery, true)
        }
        AdmissionEntry::PendingWorker if reserved => (
            AdmissionKind::Activation,
            RecoveryFence::FenceOnly(GateName::CapacityRecovery),
            false,
        ),
        _ => return None,
    };
    Some(AdmissionPlan {
        kind,
        writer: GateName::Segments,
        recovery,
        permit_existing,
        format: 1,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmissionLookup<'a> {
    pub collection: &'static str,
    pub id_field: &'static str,
    pub id: &'a str,
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures writer_admission_lookup_rule(id, plan)))]
pub fn admission_lookup(id: &str) -> AdmissionLookup<'_> {
    AdmissionLookup {
        collection: ADMISSIONS,
        id_field: "_id",
        id,
        snapshot: false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExistingAdmission<T> {
    Existing(T),
    Fence,
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_existing_admission_rule(plan, observed, result)))]
pub fn existing_admission<T>(plan: &AdmissionPlan, observed: Option<T>) -> ExistingAdmission<T> {
    match observed {
        Some(value) if plan.permit_existing => ExistingAdmission::Existing(value),
        Some(_) => ExistingAdmission::Conflict,
        None => ExistingAdmission::Fence,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures writer_recovery_proof_rule(plan, observed, stored)))]
pub fn stored_recovery_proof(
    plan: &RecoveryFence,
    observed: Option<GateProof>,
) -> Option<GateProof> {
    match plan {
        RecoveryFence::FenceAndStore(_) => observed,
        RecoveryFence::FenceOnly(_) | RecoveryFence::Skip => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(signed => ensures writer_admission_position_rule(revision, sequence, signed)))]
pub fn signed_admission_position(revision: u64, sequence: u64) -> Option<(i64, i64)> {
    if revision > i64::MAX as u64 || sequence > i64::MAX as u64 {
        return None;
    }
    Some((revision as i64, sequence as i64))
}
