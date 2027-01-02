//! On-demand renewal of encrypted provider tokens.

use std::time::{Duration, SystemTime};

use crate::access_renewal::{renewal_step, RenewalPoint, RenewalStep};
use crate::person_access::Renewal;
use bson::DateTime;
use layer2_core::StoreError;

#[cfg(test)]
use super::persistence::{DurableSubjectTokens, SecretValue};
use super::{persistence::SubjectAuthState, AuthState};
#[path = "refresh_exchange.rs"]
mod exchange;

const REFRESH_MARGIN: Duration = Duration::from_secs(60);
const DEFAULT_TOKEN_LIFETIME: Duration = Duration::from_secs(15 * 60);

#[path = "refresh_lease.rs"]
mod lease;

// formal: blocked — Apply provider mode and expiry before invalidating a credential or claiming a lease. | async, MongoDB | Decided by access_renewal::renewal_step. | auth::person_access::tests::renewal_tests::disabled_provider_skips_even_a_due_credential_before_invalidation_or_claim
pub async fn refresh_if_needed(
    auth: &AuthState,
    state: &mut SubjectAuthState,
) -> Result<(), StoreError> {
    renew_current(auth, state, false).await
}

// formal: blocked — Complete the first renewal before checking the resulting row for one further exchange. | async, HTTP | Decided by access_renewal::renewal_step and person_access::renew_again. | auth::refresh::exchange::handle_tests::an_ended_browser_grant_hands_over_once_in_the_same_call
pub(super) async fn renew_current(
    auth: &AuthState,
    state: &mut SubjectAuthState,
    force: bool,
) -> Result<(), StoreError> {
    let renewable = state.renewal() != Renewal::Absent;
    let start = |due| {
        renewal_step(RenewalPoint::Start {
            forced: force,
            renewable,
            provider: auth.requires_credential(),
            due,
        })
    };
    let step = match start(None) {
        RenewalStep::CheckDue => start(Some(due(state))),
        step => step,
    };
    match step {
        RenewalStep::Force | RenewalStep::Ordinary => {
            refresh(auth, state, step == RenewalStep::Force).await?
        }
        _ => return Ok(()),
    }
    if crate::person_access::renew_again(state.renewal(), due(state)) {
        refresh(auth, state, false).await?;
    }
    Ok(())
}

// formal: core — Schedule the first exchange only for a retained handle. | access_renewal::renewal_step
pub(super) fn renew_first(auth: std::sync::Arc<AuthState>, mut state: SubjectAuthState) {
    let first = RenewalPoint::First {
        handle: state.renewal() == Renewal::Handle,
    };
    if renewal_step(first) == RenewalStep::Force {
        tokio::spawn(async move {
            let _ = refresh(&auth, &mut state, true).await;
        });
    }
}

// formal: blocked — Claim before exchange, finish or release the claim, then reread before adopting a winner. | async, MongoDB | Decided by access_renewal::renewal_step and access_renewal::lease_update. | auth::person_access::tests::renewal_tests::a_terminal_reply_invalidates_before_the_reread_and_a_failure_releases_before_adoption
pub(super) async fn refresh(
    auth: &AuthState,
    state: &mut SubjectAuthState,
    first: bool,
) -> Result<(), StoreError> {
    let handle = state.renewal() == Renewal::Handle;
    let acquire = |off| {
        renewal_step(RenewalPoint::Acquire {
            handle,
            off,
            forced: first,
            token: state.tokens.is_some(),
        })
    };
    let step = match acquire(None) {
        RenewalStep::CheckOffer => acquire(Some(auth.access_offer.off())),
        step => step,
    };
    if step == RenewalStep::Skip {
        return Ok(());
    }
    if let Some(tokens) = state
        .tokens
        .as_ref()
        .filter(|_| step == RenewalStep::Invalidate)
    {
        auth.identity_store
            .invalidate_token(tokens.access_token.expose());
    }
    let (claim, observed) = match lease::acquire(auth, state, first).await? {
        lease::Acquisition::Current(current) => {
            *state = current;
            return Ok(());
        }
        lease::Acquisition::Owned(claim, observed) => (claim, observed),
    };
    let failure = match exchange::run(auth, &observed).await {
        Ok(tokens) => {
            if let Some(current) = claim.finish(auth, tokens).await? {
                *state = current;
                return Ok(());
            }
            None
        }
        Err(error) => {
            claim.abandon(auth).await?;
            Some(error)
        }
    };
    *state = lease::read(auth, &state.subject).await?;
    let reread = |off| {
        renewal_step(RenewalPoint::Reread {
            replaced: observed.incarnation != state.incarnation,
            advanced: observed.token_generation != state.token_generation,
            failed: failure.is_some(),
            handle,
            off,
        })
    };
    let step = match reread(None) {
        RenewalStep::CheckOffer => reread(Some(auth.access_offer.off())),
        step => step,
    };
    if step == RenewalStep::Adopt {
        return Ok(());
    }
    Err(match failure {
        Some(error) => error.into_store(),
        None => StoreError::Unavailable("subject refresh lease expired or was lost".into()),
    })
}

// formal: core — Apply the refresh margin only to renewable credentials. | access_renewal::renewal_step
pub(super) fn due(state: &SubjectAuthState) -> bool {
    let renewable = state.renewal() != Renewal::Absent;
    let expiry = state.tokens.as_ref().map(|tokens| {
        let refresh_at = tokens
            .expires_at
            .checked_sub(REFRESH_MARGIN)
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let now = SystemTime::now();
        (now >= tokens.expires_at, now >= refresh_at)
    });
    renewal_step(RenewalPoint::Clock {
        present: expiry.is_some(),
        expired: expiry.is_some_and(|(expired, _)| expired),
        near: expiry.is_some_and(|(_, near)| near),
        renewable,
    }) == RenewalStep::Ordinary
}

fn refreshed_expiry(now: SystemTime, expires_in: Option<u64>) -> Result<SystemTime, StoreError> {
    let expires_at = now
        .checked_add(expires_in.map_or(DEFAULT_TOKEN_LIFETIME, Duration::from_secs))
        .ok_or_else(|| StoreError::Malformed("provider refresh lifetime is out of range".into()))?;
    // The refresh returns this state before the next durable read. Use the
    // same millisecond expiry that the BSON subject document will retain.
    Ok(DateTime::from_system_time(expires_at).to_system_time())
}

#[cfg(test)]
#[path = "refresh_tests.rs"]
mod tests;
