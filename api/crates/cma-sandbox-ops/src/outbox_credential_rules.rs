//! Compensation credential custody and quiescence decisions.

use crate::credential_material_rules::{
    retirement_authority_matches, same_owner_scope, RetirementVersion,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_credential_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReauthorizationGate {
    Hold,
    Qualify,
    Original,
}

// Rule — A parked debt without automatic recovery must hold. With recovery, any recorded admission or parked debt requires qualification before sending.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_gate_rule(parked, admitted, recovery, result)))]
pub fn credential_gate(parked: bool, admitted: bool, recovery: bool) -> ReauthorizationGate {
    if parked && !recovery {
        ReauthorizationGate::Hold
    } else if recovery && (parked || admitted) {
        ReauthorizationGate::Qualify
    } else {
        ReauthorizationGate::Original
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GrantBaseline<T> {
    Original,
    Inspect(T),
}

// Rule — Read current owner custody only when sealed original authority exists, retaining its exact value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_grant_baseline_rule(sealed, result)))]
pub fn credential_grant_baseline<T: Copy>(sealed: Option<T>) -> GrantBaseline<T> {
    match sealed {
        Some(original) => GrantBaseline::Inspect(original),
        None => GrantBaseline::Original,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantDisposition {
    Hold,
    Send,
    CheckInitial,
    CheckReplacement,
}

// Rule — Hold on foreign scope. Send only with the full recorded admission. Otherwise check initial admission or replacement as appropriate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_grant_rule(baseline, admitted, observed, result)))]
pub fn credential_grant(
    baseline: RetirementVersion,
    admitted: Option<RetirementVersion>,
    observed: RetirementVersion,
) -> GrantDisposition {
    if !same_owner_scope(&observed.scope, &baseline.scope) {
        return GrantDisposition::Hold;
    }
    match admitted {
        Some(previous) if retirement_authority_matches(previous, observed, None) => {
            GrantDisposition::Send
        }
        Some(_) => GrantDisposition::CheckReplacement,
        None => GrantDisposition::CheckInitial,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiptDisposition {
    AuthorityMismatch,
    ProofUnavailable,
    Verified,
}

// Rule — The exact key receipt must identify provider, owner and key before checking terminality, and terminality still requires a valid receipt identity and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_receipt_rule(provider, owner, key, pending, valid_id, revision, result)))]
pub fn credential_receipt(
    provider: bool,
    owner: bool,
    key: bool,
    pending: bool,
    valid_id: bool,
    revision: u64,
) -> ReceiptDisposition {
    if !provider || !owner || !key {
        ReceiptDisposition::AuthorityMismatch
    } else if pending {
        ReceiptDisposition::ProofUnavailable
    } else if !valid_id || revision == 0 {
        ReceiptDisposition::AuthorityMismatch
    } else {
        ReceiptDisposition::Verified
    }
}

// Rule — A signed clock window sums without wrapping and clamps at the signed clock limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_quiesce_at_rule(anchor, window, result)))]
pub fn credential_quiesce_at(anchor: i64, window: i64) -> i64 {
    let sum = anchor as i128 + window as i128;
    if sum > i64::MAX as i128 {
        i64::MAX
    } else if sum < i64::MIN as i128 {
        i64::MIN
    } else {
        sum as i64
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MintListingDecision {
    Settle,
    Watch,
    Defer { due: i64, anchor: Option<i64> },
}

// Rule — An empty unlinked mint inventory read may finish with a watch only after the pre-read server time reaches the quiescence deadline; otherwise defer and persist a missing anchor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_mint_listing_rule(revoked, quiescence, pre_read, result)))]
pub fn credential_mint_listing(
    revoked: usize,
    quiescence: Option<(Option<i64>, i64)>,
    pre_read: Option<i64>,
) -> MintListingDecision {
    if revoked != 0 {
        return MintListingDecision::Settle;
    }
    match (quiescence, pre_read) {
        (Some((anchor, window)), Some(read)) => {
            let anchored = match anchor {
                Some(value) => value,
                None => read,
            };
            let due = credential_quiesce_at(anchored, window);
            if read < due {
                MintListingDecision::Defer {
                    due,
                    anchor: if anchor.is_none() {
                        Some(anchored)
                    } else {
                        None
                    },
                }
            } else {
                MintListingDecision::Watch
            }
        }
        _ => MintListingDecision::Settle,
    }
}

// Rule — Multiple deferred targets retain the latest due time and the first supplied anchor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_merge_deferral_rule(prior, due, anchor, result)))]
pub fn credential_merge_deferral(
    prior: Option<(i64, Option<i64>)>,
    due: i64,
    anchor: Option<i64>,
) -> (i64, Option<i64>) {
    match prior {
        Some((prior_due, prior_anchor)) => (
            prior_due.max(due),
            if prior_anchor.is_some() {
                prior_anchor
            } else {
                anchor
            },
        ),
        None => (due, anchor),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpRefusal {
    Unavailable,
    Reauthorization,
    AuthorityMismatch,
}

// Rule — Retry transport loss, timeout, throttle and server failure; only HTTP 401 requests reauthorization.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_http_refusal_rule(status, result)))]
pub fn credential_http_refusal(status: Option<u16>) -> HttpRefusal {
    match status {
        Some(401) => HttpRefusal::Reauthorization,
        None | Some(408 | 429 | 500..=599) => HttpRefusal::Unavailable,
        Some(_) => HttpRefusal::AuthorityMismatch,
    }
}

// Rule — A 404 can replay any exact deletion; 409 is an eligible replay only for the single-key path. Raw inventory still decides absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_delete_replay_rule(status, key_only, result)))]
pub fn credential_delete_replay(status: u16, key_only: bool) -> bool {
    status == 404 || (key_only && status == 409)
}

// Rule — The late-mint patrol uses its six fixed retry delays and caps older attempts at ten minutes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_watch_backoff_rule(attempts, result)))]
pub fn credential_watch_backoff(attempts: u64) -> i64 {
    match attempts {
        0 => 15_000,
        1 => 30_000,
        2 => 60_000,
        3 => 120_000,
        4 => 300_000,
        _ => 600_000,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialFailure {
    Retry(crate::outbox_rules::AttemptError),
    Permanent(crate::outbox_rules::AttemptError),
    CustodyLost,
}
