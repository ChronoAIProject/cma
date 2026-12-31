//! Admission and effect ordering for removing a retained Agent slot.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("slot_purge_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PurgeWorktree<'a> {
    pub workspace: &'a [u8],
    pub name: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PurgeRetained<'a, D> {
    pub fence: u64,
    pub operation: &'a str,
    pub detail: D,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PurgeBinding<'a, D> {
    UseCurrent,
    TreatAsUnbound,
    Refuse,
    CheckoutRetained(&'a str, D),
}

#[cfg_attr(verus_keep_ghost, verus_spec(choice => ensures purge_binding_rule(current, target, retained, fence, choice)))]
pub fn purge_binding<'a, D>(
    current: PurgeWorktree<'a>,
    target: Option<PurgeWorktree<'a>>,
    retained: Option<PurgeRetained<'a, D>>,
    fence: u64,
) -> PurgeBinding<'a, D> {
    if let Some(target) = target {
        if !crate::enforcement::exact_bytes(current.workspace, target.workspace)
            || !crate::enforcement::exact_bytes(current.name, target.name)
        {
            return match retained {
                Some(refusal)
                    if fence > refusal.fence
                        && crate::enforcement::exact_bytes(current.workspace, target.workspace) =>
                {
                    PurgeBinding::TreatAsUnbound
                }
                _ => PurgeBinding::Refuse,
            };
        }
    }
    match retained {
        Some(refusal) => PurgeBinding::CheckoutRetained(refusal.operation, refusal.detail),
        None => PurgeBinding::UseCurrent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(inspect => ensures purge_inspection_rule(bound, target, inspect)))]
pub fn purge_inspection<B, W>(bound: &Option<B>, target: Option<W>) -> Option<W> {
    if bound.is_some() {
        None
    } else {
        target
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures purge_check_present_rule(observed, target, check)))]
pub fn purge_check_present<M, W>(observed: Option<M>, target: W) -> Option<W> {
    if observed.is_some() {
        Some(target)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PurgeAbsence<R> {
    Continue,
    Refuse,
    Fenced(R),
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures purge_absence_result_rule(observed, next)))]
pub fn purge_absence_result<R>(observed: Result<bool, R>) -> PurgeAbsence<R> {
    match observed {
        Ok(true) => PurgeAbsence::Continue,
        Ok(false) => PurgeAbsence::Refuse,
        Err(refusal) => PurgeAbsence::Fenced(refusal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PurgePreflight<'a, P, S> {
    CheckPublication(&'a P),
    StopWriter(&'a P, &'a S),
}

#[cfg_attr(verus_keep_ghost, verus_spec(steps => ensures purge_preflight_rule(permit, slot, steps)))]
pub fn purge_preflight<'a, P, S>(permit: &'a P, slot: &'a S) -> [PurgePreflight<'a, P, S>; 2] {
    [
        PurgePreflight::CheckPublication(permit),
        PurgePreflight::StopWriter(permit, slot),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(continue_purge => ensures purge_conflict_binding_rule(binding, continue_purge)))]
pub fn purge_conflict_binding<T>(binding: Option<(T, bool)>) -> Option<T> {
    match binding {
        Some((record, true)) => Some(record),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PurgeArtifact<B, O, S> {
    Trash(B, O),
    InspectHome(S),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures purge_artifact_rule(binding, operation, slot, action)))]
pub fn purge_artifact<B, O, S>(
    binding: Option<B>,
    operation: O,
    slot: S,
) -> PurgeArtifact<B, O, S> {
    match binding {
        Some(binding) => PurgeArtifact::Trash(binding, operation),
        None => PurgeArtifact::InspectHome(slot),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures purge_unbound_home_rule(home, clear)))]
pub fn purge_unbound_home<M>(home: Option<M>) -> bool {
    home.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PurgeReceipt<O, S> {
    pub operation: O,
    pub slot: S,
    pub live_processes: i32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(receipt => ensures purge_receipt_rule(operation, slot, receipt)))]
pub fn purge_receipt<O, S>(operation: O, slot: S) -> PurgeReceipt<O, S> {
    PurgeReceipt {
        operation,
        slot,
        live_processes: 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures purge_pending_conflict_rule(pending, requested, recorded, selected)))]
pub fn purge_pending_conflict(pending: bool, requested: Option<&[u8]>, recorded: &[u8]) -> bool {
    pending
        && match requested {
            None => true,
            Some(workspace) => crate::enforcement::exact_bytes(workspace, recorded),
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures purge_read_pending_rule(observed, selected)))]
pub fn purge_read_pending<T, E>(observed: Result<Option<T>, E>) -> Option<T> {
    match observed {
        Ok(binding) => binding,
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures purge_pending_directory_rule(directory, name, action)))]
pub fn purge_pending_directory<N>(directory: bool, name: N) -> Option<N> {
    if directory {
        Some(name)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures purge_checkout_adoption_rule(observed, operation, matched)))]
pub fn purge_checkout_adoption(observed: Option<(&[u8], bool)>, operation: &[u8]) -> bool {
    match observed {
        None => true,
        Some((owner, populated)) => !populated && crate::enforcement::exact_bytes(owner, operation),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(inspect => ensures purge_checkout_home_rule(retained, inspect)))]
pub fn purge_checkout_home<T>(retained: &Option<T>) -> bool {
    retained.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures purge_checkout_retained_rule(observed, detail, action)))]
pub fn purge_checkout_retained<R, D>(observed: Result<(), R>, detail: D) -> Result<D, R> {
    match observed {
        Ok(()) => Ok(detail),
        Err(refusal) => Err(refusal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CheckoutIdentity<'a> {
    pub operation: &'a [u8],
    pub workspace: &'a [u8],
    pub worktree: PurgeWorktree<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CheckoutUse<'a> {
    pub registered: bool,
    pub adoption: Option<(&'a [u8], bool)>,
    pub conversation: bool,
    pub writer: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(admit => ensures purge_checkout_identity_rule(current, expected, usage, admit)))]
pub fn purge_checkout_identity(
    current: CheckoutIdentity<'_>,
    expected: CheckoutIdentity<'_>,
    usage: CheckoutUse<'_>,
) -> bool {
    use crate::enforcement::exact_bytes;
    exact_bytes(current.operation, expected.operation)
        && exact_bytes(current.workspace, expected.workspace)
        && exact_bytes(current.worktree.workspace, expected.worktree.workspace)
        && exact_bytes(current.worktree.name, expected.worktree.name)
        && !usage.registered
        && purge_checkout_adoption(usage.adoption, current.operation)
        && !usage.conversation
        && !usage.writer
}
