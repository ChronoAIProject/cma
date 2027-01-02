//! Compare the retained credential only after the selected token is known.
use super::{
    identity, AuthState, CustodyError, DurableSubjectTokens, SubjectAuthState, SystemTime,
};
use crate::auth::browser_session::expiry_is_live;
use crate::renewal_checks::{custody_step, CustodyPoint, CustodyStep};

// formal: blocked — Read the current subject only for a selected token and preserve store failures before checking custody. | async, MongoDB | Decided by renewal_checks::custody_step. | auth::refresh::tests::custody_reads_only_after_selection_and_preserves_store_failure
pub(in crate::auth) async fn current_custody(
    auth: &AuthState,
    state: &SubjectAuthState,
) -> Result<(), CustodyError> {
    let selected = custody_step(CustodyPoint::Selected {
        token: state.tokens.is_some(),
    });
    let (CustodyStep::Read, Some(tokens)) = (selected, state.tokens.as_ref()) else {
        return Err(CustodyError::Changed);
    };
    let current = auth.store.subject(&state.subject).await?;
    require_matching_custody(state, tokens, current.as_ref(), false)
}

// formal: blocked — Sample the clock only for matching custody and record the authority change only for a changed row. | SystemTime::now and identity::verification_failure | Decided by renewal_checks::custody_step and rules::browser_expiry_is_live. | auth::refresh::tests::custody_reads_only_after_selection_and_preserves_store_failure
pub(in crate::auth) fn require_matching_custody<'a>(
    state: &SubjectAuthState,
    tokens: &DurableSubjectTokens,
    current: impl Into<Option<&'a SubjectAuthState>>,
    exact_expiry: bool,
) -> Result<(), CustodyError> {
    let current = current.into();
    let stored = current.and_then(|row| row.tokens.as_ref());
    let inspect = |live| {
        custody_step(match current {
            None => CustodyPoint::Missing,
            Some(row) => CustodyPoint::Row {
                owner: row.subject == state.subject,
                incarnation: row.incarnation == state.incarnation,
                generation: row.token_generation == state.token_generation,
                token: stored.map(|t| {
                    (
                        t.access_token == tokens.access_token,
                        t.expires_at == tokens.expires_at,
                    )
                }),
                exact: exact_expiry,
                live,
            },
        })
    };
    let answer = match inspect(None) {
        CustodyStep::CheckExpiry => {
            inspect(stored.map(|t| expiry_is_live(t.expires_at, SystemTime::now())))
        }
        other => other,
    };
    match answer {
        CustodyStep::Retain => Ok(()),
        CustodyStep::Changed => {
            identity::verification_failure("cookie", "authority_changed", None);
            Err(CustodyError::Changed)
        }
        _ => Err(CustodyError::Changed),
    }
}
