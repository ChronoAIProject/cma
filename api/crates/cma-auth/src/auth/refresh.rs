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

// formal: core — Request the ordinary pass with the current provider mode and expiry. | access_renewal::renewal_step
pub async fn refresh_if_needed(
    auth: &AuthState,
    state: &mut SubjectAuthState,
) -> Result<(), StoreError> {
    renew_current(auth, state, false).await
}

// formal: core — Choose the first pass and recheck the resulting source once with renew_again. | access_renewal::renewal_step
pub(super) async fn renew_current(
    auth: &AuthState,
    state: &mut SubjectAuthState,
    force: bool,
) -> Result<(), StoreError> {
    let step = renewal_step(RenewalPoint::Start {
        forced: force,
        renewable: state.renewal() != Renewal::Absent,
        provider: auth.requires_credential(),
        due: due(state),
    });
    if step == RenewalStep::Skip {
        return Ok(());
    }
    refresh(auth, state, step == RenewalStep::Force).await?;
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

// formal: core — Respect the offer before claiming and adopt an intervening renewal or sign-in on reread. | access_renewal::renewal_step
pub(super) async fn refresh(
    auth: &AuthState,
    state: &mut SubjectAuthState,
    first: bool,
) -> Result<(), StoreError> {
    let handle = state.renewal() == Renewal::Handle;
    let step = renewal_step(RenewalPoint::Acquire {
        handle,
        off: auth.access_offer.off(),
        forced: first,
        token: state.tokens.is_some(),
    });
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
    let step = renewal_step(RenewalPoint::Reread {
        replaced: observed.incarnation != state.incarnation,
        advanced: observed.token_generation != state.token_generation,
        failed: failure.is_some(),
        handle,
        off: auth.access_offer.off(),
    });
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
    let expiry = state.tokens.as_ref().map(|tokens| tokens.expires_at);
    let now = SystemTime::now();
    renewal_step(RenewalPoint::Clock {
        present: expiry.is_some(),
        expired: expiry.is_some_and(|at| now >= at),
        near: expiry.is_some_and(|at| {
            now >= at
                .checked_sub(REFRESH_MARGIN)
                .unwrap_or(SystemTime::UNIX_EPOCH)
        }),
        renewable: state.renewal() != Renewal::Absent,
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
