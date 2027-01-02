//! Authority selection for replacement of an API-approved Sandbox key.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_renewal_rules_spec.rs");

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RenewalAgentLineage<'a> {
    pub agent: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub created_at: &'a str,
    pub conversation: Option<&'a str>,
}

/// A persisted notice is visible only during active service.
#[cfg_attr(verus_keep_ghost, verus_spec(visible =>
    ensures renewal_notice_visibility(active, matching_hold, visible)
))]
pub fn renewal_notice_visible(active: bool, matching_hold: Option<bool>) -> bool {
    active && matches!(matching_hold, Some(true))
}

/// A settled API approval can be renewed when no Sandbox operation owns it.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures renewal_approval_candidate(terminal, operation_in_flight, authority_id, eligible)
))]
pub fn renewal_approval_can_offer_agent(
    terminal: bool,
    operation_in_flight: bool,
    authority_id: Option<&[u8]>,
) -> bool {
    let prefix = [b'o', b'w', b'n', b'e', b'r', b'-', b'a', b'p', b'i', b':'];
    match authority_id {
        Some(id) => terminal && !operation_in_flight && id.starts_with(&prefix),
        None => false,
    }
}

/// The Agent that made the approval must still have its original lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures renewal_agent_eligibility(live, stopping, approved, observed, eligible)
))]
pub fn renewal_agent_is_original(
    live: bool,
    stopping: bool,
    approved: RenewalAgentLineage<'_>,
    observed: RenewalAgentLineage<'_>,
) -> bool {
    live && !stopping
        && approved.agent == observed.agent
        && approved.sandbox == observed.sandbox
        && approved.owner == observed.owner
        && approved.created_at == observed.created_at
        && match (approved.conversation, observed.conversation) {
            (Some(approved), Some(observed)) => approved == observed,
            _ => false,
        }
}

/// Keep evidence only while its approval owns the scope or may still apply.
#[cfg_attr(verus_keep_ghost, verus_spec(keep =>
    ensures renewal_evidence_retention(id, current, pending@, keep)
))]
pub fn retain_renewal_approval_evidence(
    id: &str,
    current: Option<&str>,
    pending: &[String],
) -> bool {
    if let Some(current) = current {
        if current == id {
            return true;
        }
    }
    pending.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(equal: bool => ensures equal == (candidate@ == id@)))]
        |candidate| candidate.as_str() == id,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(applied =>
    ensures renewal_parent_write_result(matched, applied)
))]
pub fn renewal_parent_write_applied(matched: u64) -> bool {
    matched == 1
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RenewalContinuation {
    Renew,
    ReadMaintenance,
    Ordinary,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures renewal_continuation_result(authority, needs_key, pending_key, revoke_debt, maintenance, plan)
))]
pub fn renewal_continuation(
    authority: Option<&[u8]>,
    needs_key: bool,
    pending_key: bool,
    revoke_debt: bool,
    maintenance: Option<(bool, bool)>,
) -> RenewalContinuation {
    if renewal_approval_can_offer_agent(true, false, authority)
        && (needs_key || pending_key || revoke_debt)
    {
        return RenewalContinuation::Renew;
    }
    match maintenance {
        None => RenewalContinuation::ReadMaintenance,
        Some((claim, hold)) if claim || hold => RenewalContinuation::Renew,
        Some(_) => RenewalContinuation::Ordinary,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures renewal_revocation_debt_result(request, retained@, found)
))]
pub fn renewal_revocation_debt_is_retained(
    request: (&str, &str),
    retained: &[(&str, &str)],
) -> bool {
    retained.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(equal: bool =>
            ensures equal == (candidate.0@ == request.0@ && candidate.1@ == request.1@)
        ))]
        |candidate| candidate.0 == request.0 && candidate.1 == request.1,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ApprovalBearerRoute {
    Ordinary,
    Refused,
    Live,
    Boundary,
    Expired,
}

/// An ambiguous refusal after expiry is rechecked in a later claim.
#[cfg_attr(verus_keep_ghost, verus_spec(defer =>
    ensures live_approval_refusal_result(route, defer)
))]
pub fn live_approval_refusal_should_defer(route: ApprovalBearerRoute) -> bool {
    matches!(
        route,
        ApprovalBearerRoute::Boundary | ApprovalBearerRoute::Expired
    )
}

/// The recorded expiry second can coincide with MongoDB's removal of custody.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures approval_expiry_result(authority_id, expiry, now, policy_revision, expected_policy, has_grant, has_replay_principal, route)
))]
pub fn approval_bearer_route(
    authority_id: Option<&[u8]>,
    expiry: Option<u64>,
    now: u64,
    policy_revision: u64,
    expected_policy: u64,
    has_grant: bool,
    has_replay_principal: bool,
) -> ApprovalBearerRoute {
    let Some(authority_id) = authority_id else {
        return ApprovalBearerRoute::Ordinary;
    };
    let personal_prefix = [b'p', b'e', b'r', b's', b'o', b'n', b'a', b'l', b':'];
    if authority_id.len() > personal_prefix.len() && authority_id.starts_with(&personal_prefix) {
        return ApprovalBearerRoute::Ordinary;
    }
    let api_prefix = [b'o', b'w', b'n', b'e', b'r', b'-', b'a', b'p', b'i', b':'];
    if !authority_id.starts_with(&api_prefix) {
        return ApprovalBearerRoute::Refused;
    }
    let Some(expiry) = expiry else {
        return ApprovalBearerRoute::Refused;
    };
    if expiry == 0 || policy_revision != expected_policy || has_grant || has_replay_principal {
        return ApprovalBearerRoute::Refused;
    }
    if now > expiry {
        ApprovalBearerRoute::Expired
    } else if now < expiry {
        ApprovalBearerRoute::Live
    } else {
        ApprovalBearerRoute::Boundary
    }
}

/// Only independently presented credentials need fresh consent evidence at approval.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures approval_consent_read_rule(independent, read)))]
pub fn should_read_approval_consent<T>(independent: Option<Option<T>>) -> bool {
    matches!(independent, Some(_))
}

/// A failed token read requires approval only when the provider confirms absence.
#[cfg_attr(verus_keep_ghost, verus_spec(requires_approval => ensures renewal_token_unavailable_rule(presence, requires_approval)))]
pub fn renewal_token_unavailable_requires_approval(presence: Option<bool>) -> bool {
    matches!(presence, Some(false))
}

/// Log a failed renewal wake or a wake that timed out.
#[cfg_attr(verus_keep_ghost, verus_spec(log => ensures renewal_wake_report_rule(outcome, log)))]
pub fn renewal_wake_needs_log<E, T>(outcome: Result<Result<(), E>, T>) -> bool {
    match outcome {
        Ok(Ok(())) => false,
        Ok(Err(_)) | Err(_) => true,
    }
}

/// Return provider evidence only when the presented credential could read it.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures renewal_consent_observation_rule(read, evidence)))]
pub fn observed_renewal_consent<T>(read: Result<Option<T>, ()>) -> Option<T> {
    read.unwrap_or(None)
}

/// Current owner and live provider grant must cover the original approval.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures renewal_allowed(approved_ms, present, last_disabled_ms, recorded_id, current_grant, allowed)))]
pub fn may_renew_approved_scope(
    approved_ms: i64,
    present: bool,
    last_disabled_ms: Option<i64>,
    recorded_id: Option<Option<u128>>,
    current_grant: Option<(u128, u64)>,
) -> bool {
    if !present || approved_ms <= 0 {
        return false;
    }
    if let Some(cutoff) = last_disabled_ms {
        if cutoff >= approved_ms {
            return false;
        }
    }
    match current_grant {
        Some((id, granted_at)) => match recorded_id {
            Some(Some(recorded_id)) => id == recorded_id,
            Some(None) => false,
            None => granted_at <= approved_ms as u64,
        },
        None => false,
    }
}

/// Every service named in the prepared request must be covered by the live grant.
#[cfg_attr(verus_keep_ghost, verus_spec(covers =>
    ensures renewal_scope_coverage(all_services, required@, allowed@, covers)
))]
pub fn renewal_scope_covers(all_services: bool, required: &[String], allowed: &[String]) -> bool {
    if all_services {
        return true;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            !all_services,
            i <= required@.len(),
            covered_prefix(required@, allowed@, i as int),
        decreases required@.len() - i,
    ))]
    while i < required.len() {
        let id = &required[i];
        let found = allowed.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(equal: bool =>
                ensures equal == (candidate@ == id@)
            ))]
            |candidate| candidate.as_str() == id.as_str(),
        );
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(id@ == required@[i as int]@);
        }
        if !found {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!service_is_covered(required@[i as int], allowed@));
                assert(!covered_prefix(required@, allowed@, required@.len() as int));
                assert(renewal_scope_coverage(all_services, required@, allowed@, false));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(service_is_covered(required@[i as int], allowed@));
            assert(covered_prefix(required@, allowed@, i as int + 1));
        }
        i += 1;
    }
    true
}

/// Holds apply to one key generation and the service scope that requested it.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures renewal_scope_match_result(held, current, matches)
))]
pub fn renewal_scope_matches(held: (i64, i64), current: (i64, i64)) -> bool {
    held.0 == current.0 && held.1 == current.1
}

/// An owner wake invalidates the hold written by any earlier claim.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures renewal_wake_result(claim_revision, owner_revision, current)
))]
pub fn renewal_wake_is_current(claim_revision: i64, owner_revision: i64) -> bool {
    claim_revision == owner_revision
}

/// Give an owner seven days to act, or notify immediately for a blocked scope change.
#[cfg_attr(verus_keep_ghost, verus_spec(due =>
    ensures renewal_notice_result(approval_required, scope_needs_key, current_expiry, now_seconds, due)
))]
pub fn renewal_notice_due(
    approval_required: bool,
    scope_needs_key: bool,
    current_expiry: Option<u64>,
    now_seconds: u64,
) -> bool {
    if !approval_required {
        return false;
    }
    let notice_window_seconds = 7 * 24 * 60 * 60;
    scope_needs_key
        || match current_expiry {
            Some(expiry) => expiry <= now_seconds || expiry - now_seconds <= notice_window_seconds,
            None => false,
        }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RenewalHold {
    pub failures: i64,
    pub retry_at_ms: i64,
    pub notice: bool,
    pub append_notice: bool,
}

/// Persist a bounded growing delay and emit a notice only on its first transition.
#[cfg_attr(verus_keep_ghost, verus_spec(hold =>
    ensures renewal_hold_result(previous, announce, now_ms, hold)
))]
pub fn next_renewal_hold(
    previous: Option<(i64, bool)>,
    announce: bool,
    now_ms: i64,
) -> RenewalHold {
    let (failures, notified) = match previous {
        Some((i64::MAX, notified)) => (i64::MAX, notified),
        Some((failures, notified)) => (failures + 1, notified),
        None => (1, false),
    };
    let delay = match failures {
        ..=1 => 60_000,
        2 => 120_000,
        3 => 300_000,
        _ => 900_000,
    };
    RenewalHold {
        failures,
        retry_at_ms: if now_ms > i64::MAX - delay {
            i64::MAX
        } else {
            now_ms + delay
        },
        notice: notified || announce,
        append_notice: announce && !notified,
    }
}

// Rule — Select every current or pending approval position in the supplied order.
#[cfg_attr(verus_keep_ghost, verus_spec(positions =>
    ensures retained_approval_positions_rule(approval_ids@, current, pending@, positions@),
))]
pub fn retained_approval_positions(
    approval_ids: &[&str],
    current: Option<&str>,
    pending: &[String],
) -> Vec<usize> {
    let mut retained = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= approval_ids.len(),
            retained@ == retained_approval_positions_prefix(approval_ids@, current, pending@, index as nat),
        decreases approval_ids.len() - index,
    ))]
    while index < approval_ids.len() {
        if retain_renewal_approval_evidence(approval_ids[index], current, pending) {
            retained.push(index);
        }
        index += 1;
    }
    retained
}
