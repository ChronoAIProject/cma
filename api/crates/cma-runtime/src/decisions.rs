#[cfg(verus_keep_ghost)]
include!("decisions_spec.rs");

/// An owner may renew its exact live record or replace it at a greater epoch.
// Rule — Admit a new or higher-epoch owner and renew only an exact, live current owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_is_admissible(current, incoming, exact_owner, retired, result)))]
pub fn admit_owner(current: Option<u64>, incoming: u64, exact_owner: bool, retired: bool) -> bool {
    match current {
        None => true,
        Some(epoch) => incoming > epoch || (incoming == epoch && exact_owner && !retired),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revocation {
    IgnoreObsolete,
    RefuseConflictingOwner,
    Record,
}

/// A revoke at the current epoch must name the recorded owner.
// Rule — Ignore an obsolete revoke and refuse conflicting ownership at the current epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_revocation(current, incoming, exact_owner, result)))]
pub fn revoke_owner(current: Option<u64>, incoming: u64, exact_owner: bool) -> Revocation {
    if let Some(epoch) = current {
        if incoming < epoch {
            return Revocation::IgnoreObsolete;
        }
        if incoming == epoch && !exact_owner {
            return Revocation::RefuseConflictingOwner;
        }
    }
    Revocation::Record
}

/// Return the stored fence only when it refuses a request.
// Rule — Return the exact current fence when the offered fence is strictly lower.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fence_refusal(accepted, current, result)))]
pub fn stale_fence(accepted: u64, current: u64) -> Option<u64> {
    if accepted < current {
        Some(current)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerBegin {
    Start,
    Resume,
    Replay,
    Invalid,
}

/// Interpret the persisted mutation state and presence of a terminal outcome.
// Rule — Start an admitted entry, resume a started entry, replay terminal evidence and refuse inconsistent stored states.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures begin_disposition(state, has_outcome, result)))]
pub fn begin_ledger_entry(state: i64, has_outcome: bool) -> LedgerBegin {
    match (state, has_outcome) {
        (0, false) => LedgerBegin::Start,
        (1, false) => LedgerBegin::Resume,
        (2..=4, true) => LedgerBegin::Replay,
        _ => LedgerBegin::Invalid,
    }
}

/// A desktop generation may retry after its first four retained failures.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FAILURE_LIMIT: usize = 5;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FIRST_DELAY_SECONDS: u64 = 1;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_DELAY_SECONDS: u64 = 16;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryDelay {
    pub wait_seconds: u64,
    pub next_seconds: u64,
}

/// The rolling window excludes failures at least ten minutes old.
// Rule — Discard a retained failure when it reaches ten minutes old.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failure_window(age_seconds, result)))]
pub fn restart_failure_expired(age_seconds: u64) -> bool {
    age_seconds >= 600
}

/// A ready desktop regains its initial retry delay at one minute.
// Rule — Reset the delay after a ready period of at least one minute.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures healthy_period(age_seconds, result)))]
pub fn restart_healthy(age_seconds: u64) -> bool {
    age_seconds >= 60
}

/// Select the delay after recording one failure in the current rolling window.
// Rule — Allow four retained failures and double the selected delay up to sixteen seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_schedule(failures, prior_delay, healthy, result)))]
pub fn restart_delay(failures: usize, prior_delay: u64, healthy: bool) -> Option<RetryDelay> {
    if failures >= FAILURE_LIMIT {
        return None;
    }
    let wait_seconds = if healthy {
        FIRST_DELAY_SECONDS
    } else {
        prior_delay
    };
    let next_seconds = if wait_seconds >= MAX_DELAY_SECONDS / 2 {
        MAX_DELAY_SECONDS
    } else {
        2 * wait_seconds
    };
    Some(RetryDelay {
        wait_seconds,
        next_seconds,
    })
}

/// Accept a visible, bounded name formed by ASCII letters, digits, and ._-.
// Rule — Admit one nonhidden name of up to 64 ASCII letters, digits, dots, underscores or hyphens.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures safe_component_name(bytes, result)))]
pub fn safe_component(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 64 || bytes[0] == b'.' {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@.len() <= 64,
            bytes@.len() > 0,
            bytes@[0] != b'.',
            index <= bytes@.len(),
            forall|i: int| 0 <= i < index ==> component_alphabet(#[trigger] bytes@[i]),
        decreases bytes@.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Provisioned,
    Installed,
    Credentialed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialAction {
    Activate,
    Replace,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialRefusal {
    InvalidOperation,
    GithubRouteUnavailable,
    InstallationPending,
}

/// Refuse malformed operation IDs before checking support for a requested route.
// Rule — Refuse the operation ID length before considering a requested GitHub credential route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_request_order(operation_len, route_requested, route_available, result)))]
pub fn credential_request(
    operation_len: usize,
    route_requested: bool,
    route_available: bool,
) -> Result<(), CredentialRefusal> {
    if operation_len == 0 || operation_len > 256 {
        return Err(CredentialRefusal::InvalidOperation);
    }
    if route_requested && !route_available {
        return Err(CredentialRefusal::GithubRouteUnavailable);
    }
    Ok(())
}

/// First delivery activates the proxies after installation. Rotation reuses them.
// Rule — Refuse credential delivery until installation, activate on first delivery and replace on rotation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_phase(phase, result)))]
pub fn credential_action(phase: Phase) -> Result<CredentialAction, CredentialRefusal> {
    match phase {
        Phase::Provisioned => Err(CredentialRefusal::InstallationPending),
        Phase::Installed => Ok(CredentialAction::Activate),
        Phase::Credentialed => Ok(CredentialAction::Replace),
    }
}
