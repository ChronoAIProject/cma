//! Decisions over the provider's parsed callback parameters.

use crate::auth::records::RegistrationDecision;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("login_callback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackCode<'a> {
    Cancelled,
    Missing,
    Exchange(&'a str),
}

// Rule — A provider error takes precedence over the code. Otherwise carry the original nonblank code.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_code_rule(error, code, result),
))]
pub fn select_callback_code<'a>(error: Option<&str>, code: Option<&'a str>) -> CallbackCode<'a> {
    if error.is_some() {
        return CallbackCode::Cancelled;
    }
    match code {
        Some(original) if cma_types::nonblank(original) => CallbackCode::Exchange(original),
        _ => CallbackCode::Missing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackEntry<'a> {
    Redirect,
    MissingState,
    ReadBinding(&'a str),
}

// Rule — Only provider mode accepts an attempt, and the binding belongs to its exact state.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_entry_rule(provider, state, result),
))]
pub fn select_callback_entry(provider: bool, state: Option<&str>) -> CallbackEntry<'_> {
    if !provider {
        return CallbackEntry::Redirect;
    }
    match state {
        None => CallbackEntry::MissingState,
        Some(state) => CallbackEntry::ReadBinding(state),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackCustody {
    Expired,
    Reserve,
    Continue,
}

// Rule — An expired attempt cannot reserve custody; only a live legacy attempt needs reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_custody_rule(remaining_nanos, reserved, result),
))]
pub fn select_callback_custody(remaining_nanos: Option<u128>, reserved: bool) -> CallbackCustody {
    if !crate::rules::browser_expiry_is_live(remaining_nanos) {
        CallbackCustody::Expired
    } else if reserved {
        CallbackCustody::Continue
    } else {
        CallbackCustody::Reserve
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackWrite<E> {
    Committed,
    Superseded,
    Failed(E),
}

// Rule — Only an acknowledged write allows continuation. An error keeps the original diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_write_rule(write, result),
))]
pub fn select_callback_write<E>(write: Result<bool, E>) -> CallbackWrite<E> {
    match write {
        Ok(true) => CallbackWrite::Committed,
        Ok(false) => CallbackWrite::Superseded,
        Err(error) => CallbackWrite::Failed(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CallbackCleanup {
    pub revoke_binding: bool,
    pub replace_with_return_redirect: bool,
}

// Rule — Revoke custody unless the callback set a cookie; only silent non-redirects return to the app.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_cleanup_rule(set_cookie, silent, redirect, result),
))]
pub fn plan_callback_cleanup(set_cookie: bool, silent: bool, redirect: bool) -> CallbackCleanup {
    CallbackCleanup {
        revoke_binding: !set_cookie,
        replace_with_return_redirect: silent && !redirect,
    }
}

// Rule — Use the provider's access lifetime, defaulting to 15 minutes and capping at one day.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_lifetime_rule(provider_seconds, result),
))]
pub fn callback_lifetime_seconds(provider_seconds: Option<u64>) -> u64 {
    let requested = match provider_seconds {
        Some(seconds) => seconds,
        None => 15 * 60,
    };
    if requested <= 24 * 60 * 60 {
        requested
    } else {
        24 * 60 * 60
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExplicitStart<T> {
    Silent,
    Stored(T),
    FromExpiry,
}

// Rule — Record an explicit sign-in using its stored start or derive it from expiry for older rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_explicit_start_rule(silent, started_at, result),
))]
pub fn callback_explicit_start<T>(silent: bool, started_at: Option<T>) -> ExplicitStart<T> {
    if silent {
        return ExplicitStart::Silent;
    }
    match started_at {
        Some(started_at) => ExplicitStart::Stored(started_at),
        None => ExplicitStart::FromExpiry,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SilentCallback {
    Continue,
    Consent,
    Return,
}

// Rule — Retry consent only on the provider's first consent-required response while signed in.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_silent_rule(error, signed_out, consent_requested, result),
))]
pub fn select_silent_callback(
    error: Option<&str>,
    signed_out: bool,
    consent_requested: bool,
) -> SilentCallback {
    match error {
        Some(label) if label == "consent_required" && !signed_out && !consent_requested => {
            SilentCallback::Consent
        }
        Some(_) => SilentCallback::Return,
        None if signed_out => SilentCallback::Return,
        None => SilentCallback::Continue,
    }
}

// Rule — A callback with no stored attempt falls back silently only for states minted with the silent prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_silent_state_rule(bytes@, result),
))]
pub fn callback_has_silent_state(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == b's' && bytes[1] == b'.'
}

// Rule — Preserve the exact supplied destination; use the app root when no destination exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_target_rule(return_to, result),
))]
pub fn callback_target(return_to: Option<&str>) -> &str {
    match return_to {
        Some(target) => target,
        None => "/",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConsumedAttempt<T, E> {
    Use(T),
    RefuseScope(T),
    Missing,
    StoreError(E),
}

// Rule — Only a consumed attempt from the allowed callback route may reach sign-in.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_consumed_rule(consumed, allow_actor_links, result),
))]
pub fn accept_consumed_attempt<T, E>(
    consumed: Result<Option<(T, bool)>, E>,
    allow_actor_links: bool,
) -> ConsumedAttempt<T, E> {
    match consumed {
        Ok(Some((attempt, actor_link)))
            if crate::rules::login_callback_accepts_attempt(allow_actor_links, actor_link) =>
        {
            ConsumedAttempt::Use(attempt)
        }
        Ok(Some((attempt, _))) => ConsumedAttempt::RefuseScope(attempt),
        Ok(None) => ConsumedAttempt::Missing,
        Err(error) => ConsumedAttempt::StoreError(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackRegistration<E> {
    Proceed,
    Closed,
    Failed(E),
}

// Rule — An admitted or existing owner may continue; a closed registration or read error prevents publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_registration_rule(admission, result),
))]
pub fn select_callback_registration<E>(
    admission: Result<RegistrationDecision, E>,
) -> CallbackRegistration<E> {
    match admission {
        Ok(RegistrationDecision::Admitted | RegistrationDecision::Existing) => {
            CallbackRegistration::Proceed
        }
        Ok(RegistrationDecision::Closed) => CallbackRegistration::Closed,
        Err(error) => CallbackRegistration::Failed(error),
    }
}

// Rule — Publish the browser cookie only after the actor-link completion succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_release_rule(completion, target, explicit_start, result),
))]
pub fn callback_release<T, E>(
    completion: Result<(), E>,
    target: Option<&str>,
    explicit_start: Option<T>,
) -> Option<(&str, Option<T>)> {
    if completion.is_ok() {
        Some((callback_target(target), explicit_start))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CallbackToken {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<u64>,
}

// Rule — Keep all decoded token fields only when the access token contains nonblank text.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures login_callback_token_rule(decoded, selected),
))]
pub fn select_callback_token<E>(decoded: Result<CallbackToken, E>) -> Option<CallbackToken> {
    match decoded {
        Ok(token) if cma_types::nonblank(&token.access_token) => Some(token),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CallbackPersistenceStage {
    Audit,
    Subject,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackPersistenceRefusal<E> {
    AuditUnavailable,
    SubjectWriteFailed(E),
}

// Rule — Acknowledge a successful audit or subject write and preserve diagnostics only for a failed subject write.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    ensures login_callback_persistence_rule(stage, write, refusal),
))]
pub fn callback_persistence_refusal<E>(
    stage: CallbackPersistenceStage,
    write: Result<(), E>,
) -> Option<CallbackPersistenceRefusal<E>> {
    let error = write.err()?;
    Some(match stage {
        CallbackPersistenceStage::Audit => CallbackPersistenceRefusal::AuditUnavailable,
        CallbackPersistenceStage::Subject => CallbackPersistenceRefusal::SubjectWriteFailed(error),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackProviderStage {
    Discovery,
    Exchange,
    Identity,
}

// Rule — Each failed provider step keeps its existing public refusal code.
#[cfg_attr(verus_keep_ghost, verus_spec(code =>
    ensures callback_provider_code_rule(stage, code),
))]
pub fn callback_provider_failure_code(stage: CallbackProviderStage) -> &'static str {
    match stage {
        CallbackProviderStage::Discovery => "identity_discovery_failed",
        CallbackProviderStage::Exchange => "identity_token_exchange_failed",
        CallbackProviderStage::Identity => "identity_resolution_failed",
    }
}

// Rule — Continue with the original provider result or retain its error under the exact stage code.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures callback_provider_read_rule(stage, observed, result),
))]
pub fn observe_callback_provider<T, E>(
    stage: CallbackProviderStage,
    observed: Result<T, E>,
) -> Result<T, (&'static str, E)> {
    match observed {
        Ok(value) => Ok(value),
        Err(error) => Err((callback_provider_failure_code(stage), error)),
    }
}

// Rule — Silent callbacks have no explicit start. Legacy callbacks use their derived time or the epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(start =>
    ensures callback_start_observation_rule(plan, derived, epoch, start),
))]
pub fn observe_callback_start<T>(
    plan: ExplicitStart<T>,
    derived: Option<T>,
    epoch: T,
) -> Option<T> {
    match plan {
        ExplicitStart::Silent => None,
        ExplicitStart::Stored(time) => Some(time),
        ExplicitStart::FromExpiry => Some(derived.unwrap_or(epoch)),
    }
}
