//! On-demand renewal of encrypted provider tokens.

use std::time::{Duration, SystemTime};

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

// formal: core — Check the resulting row after the first lease, including a concurrent handover. | person_access::renew_again
pub async fn refresh_if_needed(
    auth: &AuthState,
    state: &mut SubjectAuthState,
) -> Result<(), StoreError> {
    if !due(state) || !auth.requires_credential() {
        return Ok(());
    }
    renew_current(auth, state, false).await
}

// formal: core — Renew the observed generation under the existing lease, then check the resulting row once, including a concurrent handover. | person_access::renew_again
pub(super) async fn renew_current(
    auth: &AuthState,
    state: &mut SubjectAuthState,
    force: bool,
) -> Result<(), StoreError> {
    if force && state.renewal() == crate::person_access::Renewal::Absent {
        return Ok(());
    }
    refresh(auth, state, force).await?;
    if crate::person_access::renew_again(state.renewal(), due(state)) {
        refresh(auth, state, false).await?;
    }
    Ok(())
}

// formal: core — A newly acquired handle needs one exchange to enter its ordinary idle period. | person_access::renewal
pub(super) fn renew_first(auth: std::sync::Arc<AuthState>, mut state: SubjectAuthState) {
    if state.renewal() == crate::person_access::Renewal::Handle {
        tokio::spawn(async move {
            let _ = refresh(&auth, &mut state, true).await;
        });
    }
}

// formal: core — Both the first exchange and ordinary renewal use the observed generation and the same live lease. | person_access::renewal
pub(super) async fn refresh(
    auth: &AuthState,
    state: &mut SubjectAuthState,
    first: bool,
) -> Result<(), StoreError> {
    // Keep the handle and let the normal token expiry govern this read.
    let handle = state.renewal() == crate::person_access::Renewal::Handle;
    if handle && (auth.access_offer.off() || (!first && !auth.key_access_offered())) {
        return Ok(());
    }
    if let Some(tokens) = state.tokens.as_ref().filter(|_| !first) {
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
    let result = exchange::run(auth, &observed).await;
    match result {
        Ok(tokens) => {
            if let Some(current) = claim.finish(auth, tokens).await? {
                *state = current;
                return Ok(());
            }
            let current = lease::read(auth, &state.subject).await?;
            let changed = lease::changed(&observed, &current);
            *state = current;
            if changed {
                Ok(())
            } else {
                Err(StoreError::Unavailable(
                    "subject refresh lease expired or was lost".into(),
                ))
            }
        }
        Err(error) => {
            claim.abandon(auth).await?;
            let current = lease::read(auth, &state.subject).await?;
            let changed = lease::changed(&observed, &current);
            *state = current;
            if changed || (handle && auth.access_offer.off()) {
                Ok(())
            } else {
                Err(error.into_store())
            }
        }
    }
}

pub(super) fn due(state: &SubjectAuthState) -> bool {
    let Some(tokens) = state.tokens.as_ref() else {
        return false;
    };
    let renewable = state.renewal() != crate::person_access::Renewal::Absent;
    let refresh_at = if renewable {
        tokens
            .expires_at
            .checked_sub(REFRESH_MARGIN)
            .unwrap_or(SystemTime::UNIX_EPOCH)
    } else {
        tokens.expires_at
    };
    SystemTime::now() >= refresh_at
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
