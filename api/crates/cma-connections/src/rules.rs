#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionError {
    Forbidden,
    NotFound,
    Invalid,
    Unavailable,
    Changed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures problem_rule(error, result)))]
pub fn problem(error: ConnectionError) -> (u16, &'static str, &'static str) {
    match error {
        ConnectionError::Forbidden => (
            403,
            "forbidden",
            "This account cannot connect services for this operation.",
        ),
        ConnectionError::NotFound => (
            404,
            "connection_target_not_found",
            "The selected sandbox, profile or session is no longer available.",
        ),
        ConnectionError::Invalid => (
            422,
            "invalid_connection_request",
            "This service is not required by the selected sandbox.",
        ),
        ConnectionError::Unavailable => (
            503,
            "connection_unavailable",
            "The connection could not be verified. Please try again.",
        ),
        ConnectionError::Changed => (
            409,
            "connection_changed",
            "This connection attempt has changed. Please reconnect to continue.",
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Consent {
    Forbidden,
    SelectedServices,
    SkillCatalog,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_rule(owner_session, catalog, agent, agent_access, result)))]
pub fn consent(owner_session: bool, catalog: bool, agent: bool, agent_access: bool) -> Consent {
    if !owner_session || (catalog && (!agent || !agent_access)) {
        Consent::Forbidden
    } else if catalog {
        Consent::SkillCatalog
    } else {
        Consent::SelectedServices
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_selection_rule(required, force, subscription, result)))]
pub fn service_selection(required: bool, force: bool, subscription: bool) -> bool {
    required && (!force || subscription)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_url_rule(https, has_user, has_password, result)))]
pub fn handoff_url(https: bool, has_user: bool, has_password: bool) -> bool {
    https && !has_user && !has_password
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures requirement_path_rule(agent, has_active, result)))]
pub fn use_requirements_first(agent: bool, has_active: bool) -> bool {
    agent && !has_active
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_mask_rule(selected, observed, satisfied, result)))]
pub fn mask_active_requirement(selected: bool, observed: bool, satisfied: bool) -> bool {
    selected && observed && !satisfied
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures intent_rule(bytes, control, result)))]
pub fn valid_intent(bytes: usize, control: bool) -> bool {
    bytes > 0 && bytes <= 256 && !control
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PendingState {
    Keep,
    Expired,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_login_rule(pending, expired, stale, result)))]
pub fn observe_login(pending: bool, expired: bool, stale: bool) -> PendingState {
    if !pending {
        PendingState::Keep
    } else if expired {
        PendingState::Expired
    } else if stale {
        PendingState::Failed
    } else {
        PendingState::Keep
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owns_pending_rule(matches_intent, pending, result)))]
pub fn owns_pending(matches_intent: bool, pending: bool) -> bool {
    matches_intent && pending
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expired_write_rule(expired, writes_expiry, result)))]
pub fn refuses_expired_write(expired: bool, writes_expiry: bool) -> bool {
    expired && !writes_expiry
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures token_expiry_rule(remaining, result)))]
pub fn usable_token(remaining: Option<u128>) -> bool {
    match remaining {
        Some(nanos) => nanos > 120_000_000_000,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reusable_rule(usable, forced, refreshed, result)))]
pub fn reusable_token(usable: bool, forced: bool, refreshed: bool) -> bool {
    usable && (!forced || refreshed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_authority_rule(incarnation_matches, holder_matches, result)))]
pub fn owns_refresh(incarnation_matches: bool, holder_matches: bool) -> bool {
    incarnation_matches && holder_matches
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivered_generation_rule(active, delivered, pending, generation, floor, current, result)))]
pub fn delivered_generation(
    active: bool,
    delivered: bool,
    pending: bool,
    generation: u64,
    floor: u64,
    current: u64,
) -> bool {
    active && delivered && !pending && generation > floor && generation == current
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures applying_binding_rule(revision, scheduled, result)))]
pub fn applying_binding(revision: u64, scheduled: bool) -> bool {
    revision > 0 && scheduled
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures escaped_width_rule(byte, result)))]
pub fn escaped_width(byte: u8) -> usize {
    match byte {
        b'"' | b'\\' | b'\x08' | b'\t' | b'\n' | b'\x0c' | b'\r' => 2,
        0..=0x1f => 6,
        _ => 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sum_rule(parts@, result)))]
pub fn checked_size(parts: &[usize]) -> Option<usize> {
    let mut total = 0usize;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= parts.len(),
            total as nat == bytes_sum(parts@.take(index as int)),
        decreases parts.len() - index,
    ))]
    while index < parts.len() {
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(parts@.take((index + 1) as int).drop_last() =~= parts@.take(index as int));
            assert(parts@.take((index + 1) as int).last() == parts@[index as int]);
        }
        let Some(next) = total.checked_add(parts[index]) else {
            #[cfg(verus_keep_ghost)]
            proof! {
                prefix_sum_bound(parts@, index + 1);
            }
            return None;
        };
        total = next;
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(parts@.take(index as int) =~= parts@);
    }
    Some(total)
}
