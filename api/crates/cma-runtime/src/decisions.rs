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

/// Terminate a session after a newer owner supersedes it, or when an
/// announcement at its own epoch revokes or contradicts its owner.
// Rule — A live session survives only an older announcement or an exact non-revoking renewal at its epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_supersession(announcement, session, exact_owner, revoked, result)))]
pub fn supersedes_session(
    announcement: Option<u64>,
    session: Option<u64>,
    exact_owner: bool,
    revoked: bool,
) -> bool {
    match (announcement, session) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(target), Some(current)) => {
            target > current || (target == current && (revoked || !exact_owner))
        }
    }
}

/// Leave the current announcement in place unless a new owner advances its
/// epoch or the current exact owner changes from live to revoked.
// Rule — Record a first announcement, a higher epoch, or the current owner's first revocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures announcement_advances(current, incoming, exact_owner, previous_revoked, revoked, result)))]
pub fn advance_announcement(
    current: Option<u64>,
    incoming: u64,
    exact_owner: bool,
    previous_revoked: bool,
    revoked: bool,
) -> bool {
    match current {
        None => true,
        Some(epoch) => {
            incoming > epoch || (incoming == epoch && exact_owner && revoked && !previous_revoked)
        }
    }
}

/// The original admission fence must be present and cannot exceed the writer's fence.
// Rule — An original admission fence lies in the inclusive range from one through the offered fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures origin_is_valid(origin, offered, result)))]
pub fn valid_origin_fence(origin: u64, offered: u64) -> bool {
    origin != 0 && origin <= offered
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

/// Admit the slot spelling used by historical archive alias roots.
// Rule — A retained archive slot has at least one ASCII letter, digit, underscore or hyphen and no other byte.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_alias_slot(bytes, result)))]
pub fn archive_slot(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@.len() > 0,
            index <= bytes@.len(),
            forall|i: int| 0 <= i < index ==> archive_slot_alphabet(#[trigger] bytes@[i]),
        decreases bytes@.len() - index,
    ))]
    while index < bytes.len() {
        if !matches!(bytes[index], b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

/// Screen the byte envelope before passing a relative path to the OS path parser.
// Rule — Relative input must have one through 1024 bytes and contain neither NUL nor backslash.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relative_byte_envelope(bytes, result)))]
pub fn relative_path_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 1_024 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= bytes@.len() <= 1024,
            index <= bytes@.len(),
            forall|i: int| 0 <= i < index ==> !(#[trigger] bytes@[i] == 0 || bytes@[i] == 92),
        decreases bytes@.len() - index,
    ))]
    while index < bytes.len() {
        if matches!(bytes[index], 0 | b'\\') {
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
pub enum CredentialStep {
    BindProxies,
    Deliver,
    StartProxies,
    MarkCredentialed,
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

/// First delivery binds the proxies privately, delivers the credential, then
/// starts the proxies and publishes readiness. Rotation only delivers.
// Rule — Choose the exact credential effect sequence for each installation phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_phase(phase, result)))]
pub fn credential_plan(phase: Phase) -> Result<[Option<CredentialStep>; 4], CredentialRefusal> {
    match phase {
        Phase::Provisioned => Err(CredentialRefusal::InstallationPending),
        Phase::Installed => Ok([
            Some(CredentialStep::BindProxies),
            Some(CredentialStep::Deliver),
            Some(CredentialStep::StartProxies),
            Some(CredentialStep::MarkCredentialed),
        ]),
        Phase::Credentialed => Ok([Some(CredentialStep::Deliver), None, None, None]),
    }
}

/// Restore can establish installation readiness only from compatible completed
/// or inherited evidence. An absent or terminal installation starts provisioned.
// Rule — Recover as installed only when completed installation evidence matches the retained home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovered_phase(has_installation_result, ready, result)))]
pub fn recover_install_phase(has_installation_result: bool, ready: bool) -> Option<Phase> {
    match (has_installation_result, ready) {
        (false, _) => Some(Phase::Provisioned),
        (true, true) => Some(Phase::Installed),
        (true, false) => None,
    }
}

/// Keep the in-memory phase consistent with durable installation evidence.
// Rule — Reconciliation never removes delivered credentials and refuses an ahead-of-disk phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciled_phase(durable, current, result)))]
pub fn reconcile_install_phase(durable: Phase, current: Phase) -> Option<Phase> {
    match (durable, current) {
        (Phase::Installed, Phase::Provisioned) => Some(Phase::Installed),
        (Phase::Installed, Phase::Installed | Phase::Credentialed)
        | (Phase::Provisioned, Phase::Provisioned) => Some(current),
        _ => None,
    }
}
