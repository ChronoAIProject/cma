//! Exact lease, clock and publication decisions for late-mint patrol.

use cma_types::content_digest::order::sort_entries;

use crate::outbox_credential_rules::{
    credential_quiesce_at, credential_watch_backoff, CredentialFailure,
};
use crate::outbox_finality_rules::WatchTargetEvidence;
use crate::outbox_late_mint_state::LateMintWatchTargetState;
use crate::outbox_rules::{outbox_remaining, AttemptError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_late_mint_rules_spec.rs");

/// The evidence an issuer can supply that a managed credential is retired.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialSettlement {
    /// The issuer serves exact retirement receipts for mints and keys.
    Receipts,
    /// Settlement requires the owner's complete active key listing after deletion.
    DirectRevocation,
}

impl CredentialSettlement {
    // Rule — Select receipt settlement if configured, and direct revocation otherwise.
    #[cfg_attr(verus_keep_ghost, verus_spec(settlement => ensures patrol_configured_settlement_rule(enabled, settlement)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn from_receipts(enabled: bool) -> Self {
        if enabled {
            Self::Receipts
        } else {
            Self::DirectRevocation
        }
    }
}

// Rule — Patrol with the original effects only when they use direct revocation.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures patrol_direct_effects_rule(configured, selected)))]
pub fn patrol_direct_effects<T>(configured: Option<(CredentialSettlement, &T)>) -> Option<&T> {
    match configured {
        Some((CredentialSettlement::DirectRevocation, effects)) => Some(effects),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatrolBudget {
    Configured,
    LeaseMillis(u64),
}

// Rule — Use the smaller budget from saturated remaining lease time and exact configured nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(budget => ensures late_mint_budget_rule(observed, deadline, configured_nanos, budget)))]
pub fn late_mint_budget(observed: i64, deadline: i64, configured_nanos: u128) -> PatrolBudget {
    let remaining_ms = outbox_remaining(deadline, observed);
    if remaining_ms as u128 * 1_000_000 <= configured_nanos {
        PatrolBudget::LeaseMillis(remaining_ms)
    } else {
        PatrolBudget::Configured
    }
}

// Rule — Use the supplied delay if present or the original fixed backoff for the actual attempt count.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures late_mint_delay_rule(supplied, attempts, delay)))]
pub fn late_mint_delay(supplied: Option<i64>, attempts: u64) -> i64 {
    match supplied {
        Some(delay) => delay,
        None => credential_watch_backoff(attempts),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatrolClosure {
    Open,
    Exhausted,
    Revoked,
}

// Rule — Any open or invalid target prevents closure. Closed targets with a revoked ID retain revocation, and otherwise exhaust.
#[cfg_attr(verus_keep_ghost, verus_spec(closure => ensures late_mint_closure_rule(targets, closure)))]
pub fn late_mint_closure(targets: &[LateMintWatchTargetState]) -> PatrolClosure {
    let mut index = 0;
    let mut revoked = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= targets.len(),
            forall|i: int| 0 <= i < index ==> closed_target(#[trigger] targets@[i]),
            revoked <==> (exists|i: int| 0 <= i < index && (#[trigger] targets@[i]).revoked_key_ids@.len() > 0),
        decreases targets.len() - index,
    ))]
    while index < targets.len() {
        let target = &targets[index];
        if !matches!(target.evidence(), WatchTargetEvidence::Closed) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!closed_target(targets@[index as int]));
            }
            return PatrolClosure::Open;
        }
        if !target.revoked_key_ids.is_empty() {
            revoked = true;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(closed_target(targets@[index as int]));
            if revoked {
                assert(exists|i: int| 0 <= i <= index && (#[trigger] targets@[i]).revoked_key_ids@.len() > 0);
            }
        }
        index += 1;
    }
    if revoked {
        PatrolClosure::Revoked
    } else {
        PatrolClosure::Exhausted
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatrolProgress {
    Scanned {
        closure: PatrolClosure,
        pre_read: i64,
    },
    GrantUnavailable,
    StepFailed,
    CustodyLost,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatrolPublication {
    Exhausted { at: i64 },
    Revoked { at: i64 },
    RescheduleEmpty { due: i64 },
    RescheduleGrant { due: i64 },
    RescheduleFailure { due: i64 },
    Hold,
}

// Rule — Terminal publication retains the later observation time. Empty retries respect the horizon and all retries retain the one-millisecond floor. Custody loss has no publication.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures late_mint_publication_rule(progress, finished, delay, expires, action)))]
pub fn late_mint_publication(
    progress: PatrolProgress,
    finished: i64,
    delay: i64,
    expires: i64,
) -> PatrolPublication {
    let next = credential_quiesce_at(finished, delay);
    let floor = credential_quiesce_at(finished, 1);
    match progress {
        PatrolProgress::Scanned {
            closure: PatrolClosure::Exhausted,
            pre_read,
        } => PatrolPublication::Exhausted {
            at: finished.max(pre_read),
        },
        PatrolProgress::Scanned {
            closure: PatrolClosure::Revoked,
            pre_read,
        } => PatrolPublication::Revoked {
            at: finished.max(pre_read),
        },
        PatrolProgress::Scanned {
            closure: PatrolClosure::Open,
            ..
        } => PatrolPublication::RescheduleEmpty {
            due: next.min(expires).max(floor),
        },
        PatrolProgress::GrantUnavailable => PatrolPublication::RescheduleGrant {
            due: next.max(floor),
        },
        PatrolProgress::StepFailed => PatrolPublication::RescheduleFailure {
            due: next.max(floor),
        },
        PatrolProgress::CustodyLost => PatrolPublication::Hold,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatrolTargetAdmission {
    Skip,
    Refuse,
    Inspect,
}

// Rule — Only an active target with exact provider and a valid non-navigation mint identifier may inspect inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures patrol_target_admission_rule(status, provider, expected, mint, admission)))]
pub fn patrol_target_admission(
    status: crate::outbox_late_mint_state::LateMintTargetStatus,
    provider: &str,
    expected: &str,
    mint: &str,
) -> PatrolTargetAdmission {
    use crate::outbox_late_mint_state::LateMintTargetStatus::Active;

    if !matches!(status, Active) {
        PatrolTargetAdmission::Skip
    } else if provider != expected
        || mint == "."
        || mint == ".."
        || !cma_auth::rules::valid_provider_key_id(mint)
    {
        PatrolTargetAdmission::Refuse
    } else {
        PatrolTargetAdmission::Inspect
    }
}

// Rule — Locate every exact matching owner inventory key, in original inventory order.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures patrol_inventory_keys_rule(rows, mint, selected)))]
pub fn patrol_inventory_keys<'a>(rows: &[(&str, &'a str)], mint: &str) -> Vec<&'a str> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut positions = Seq::<int>::empty(); }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), patrol_inventory_selection(rows@, mint, index as int, selected@, positions),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = positions; }
        let (owner, key) = rows[index];
        if owner == mint {
            selected.push(key);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                positions = positions.push(index as int);
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|i: int| 0 <= i < positions.len() implies
                0 <= #[trigger] positions[i] <= index && rows@[positions[i]].0@ == mint@
                    && selected@[i] == rows@[positions[i]].1 by {
                if i < previous.len() {
                    assert(positions[i] == previous[i]);
                } else {
                    assert(positions[i] == index);
                }
            };
            assert forall|i: int, j: int| 0 <= i < j < positions.len() implies
                positions[i] < positions[j] by {
                if j < previous.len() {
                    assert(positions[i] == previous[i]);
                    assert(positions[j] == previous[j]);
                } else {
                    assert(positions[i] == previous[i]);
                    assert(positions[j] == index);
                }
            };
            assert forall|i: int| 0 <= i <= index && (#[trigger] rows@[i]).0@ == mint@
                implies positions.contains(i) by {
                let position = if i == index {
                    previous.len() as int
                } else {
                    assert(previous.contains(i));
                    choose|position: int| 0 <= position < previous.len() && previous[position] == i
                };
                assert(0 <= position < positions.len() && positions[position] == i);
            };
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if selected@.len() > 0 {
            assert(0 <= positions[0] < rows@.len());
            assert(rows@[positions[0]].0@ == mint@);
            assert(exists|i: int| 0 <= i < rows@.len() && (#[trigger] rows@[i]).0@ == mint@);
        }
        assert forall|i: int| 0 <= i < rows@.len() && (#[trigger] rows@[i]).0@ == mint@
            implies selected@.len() > 0 by {
            assert(positions.contains(i));
            let position = choose|position: int| 0 <= position < positions.len() && positions[position] == i;
            assert(position < selected@.len());
        };
    }
    selected
}

// Rule — Checkpoint when any observed key position or the list length has changed.
#[cfg_attr(verus_keep_ghost, verus_spec(changed => ensures patrol_keys_changed_rule(previous, present, changed)))]
pub fn patrol_keys_changed(previous: &[String], present: &[String]) -> bool {
    if previous.len() != present.len() {
        return true;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= previous.len(), previous.len() == present.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] previous@[i])@ == (#[trigger] present@[i])@,
        decreases previous.len() - index,
    ))]
    while index < previous.len() {
        if previous[index].as_str() != present[index].as_str() {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservedPatrolTarget {
    Revoke,
    Revoked,
    Exhausted,
    Open,
}

// Rule — An observed key needs deletion. Otherwise retain known revocations, or exhaust only with an empty read at or beyond the horizon.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures patrol_observed_target_rule(observed, revoked, read_at, horizon, result)))]
pub fn patrol_observed_target(
    observed: usize,
    revoked: usize,
    read_at: i64,
    horizon: i64,
) -> ObservedPatrolTarget {
    if observed != 0 {
        ObservedPatrolTarget::Revoke
    } else if revoked != 0 {
        ObservedPatrolTarget::Revoked
    } else if read_at >= horizon {
        ObservedPatrolTarget::Exhausted
    } else {
        ObservedPatrolTarget::Open
    }
}

// Rule — Revocation is complete only when the fresh inventory has neither any remaining ID nor an error.
#[cfg_attr(verus_keep_ghost, verus_spec(closed => ensures patrol_confirmed_revocation_rule(remaining, inventory_failed, closed)))]
pub fn patrol_confirmed_revocation(remaining: usize, inventory_failed: bool) -> bool {
    remaining == 0 && !inventory_failed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum WatchStepError<E> {
    GrantUnavailable,
    Transient(E),
    CustodyLost,
}

// Rule — A retry for the owner grant is unavailable. Custody loss stops the patrol and every other failure retains its exact reason.
#[cfg_attr(verus_keep_ghost, verus_spec(mapped => ensures patrol_credential_failure_rule(failure, mapped)))]
pub fn patrol_credential_failure(failure: CredentialFailure) -> WatchStepError<AttemptError> {
    match failure {
        CredentialFailure::Retry(AttemptError::ReauthorizationRequired) => {
            WatchStepError::GrantUnavailable
        }
        CredentialFailure::Retry(error) | CredentialFailure::Permanent(error) => {
            WatchStepError::Transient(error)
        }
        CredentialFailure::CustodyLost => WatchStepError::CustodyLost,
    }
}

// Rule — Use the exact retained reason for a retry and suppress publication whenever the claim has been lost.
#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures patrol_fault_rule(fault, reauthorization, report)))]
pub fn patrol_fault<E>(
    fault: WatchStepError<E>,
    reauthorization: E,
) -> (PatrolProgress, Option<E>) {
    match fault {
        WatchStepError::GrantUnavailable => {
            (PatrolProgress::GrantUnavailable, Some(reauthorization))
        }
        WatchStepError::Transient(error) => (PatrolProgress::StepFailed, Some(error)),
        WatchStepError::CustodyLost => (PatrolProgress::CustodyLost, None),
    }
}

// Rule — Sort all original keys by bytes and retain one key per adjacent equal run.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures patrol_normalized_keys_rule(original, selected)))]
pub fn patrol_normalized_keys(original: Vec<(&str, ())>) -> Vec<&str> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost input = original@; }
    let mut rows = original;
    sort_entries(rows.as_mut_slice());
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), ordered_permutation(input, rows@),
            selected@ == patrol_key_runs(rows@, index as int),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let key = rows[index].0;
        if index == 0 || rows[index - 1].0 != key {
            selected.push(key);
        }
        index += 1;
    }
    selected
}
