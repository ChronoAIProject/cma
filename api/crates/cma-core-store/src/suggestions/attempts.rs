//! One transaction over a stored suggestion, from its start to its known end.

use cma_kit_mongo::transactions::is_transient;
use layer2_core::sandbox::AgentReadError;
use mongodb::{error::Error, ClientSession};

use super::context::ContextError;
use super::rules::SuggestionEnd;
use crate::transaction_terminal::{
    guarded::GuardedTerminal as _,
    publication::{commit_transaction, start_transaction},
};
use crate::CoreStore;

pub(super) type AttemptEnd<T> = SuggestionEnd<T, AgentReadError, Error>;

impl CoreStore {
    // formal: no decision — Open a session and start its transaction.
    pub(super) async fn suggestion_session(&self) -> Result<ClientSession, Error> {
        let mut session = self.suggestion_rows().client().start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }
}

// formal: no decision — Keep a driver error beside the kit's answer whether its transaction is known to be aborted.
pub(super) fn driver_end<T>(error: Error) -> AttemptEnd<T> {
    SuggestionEnd::Driver {
        transient: is_transient(&error),
        error,
    }
}

/// Commit what was written. Without a write, end the transaction.
// formal: blocked — Send the one end of the transaction that fits its result. | MongoDB ClientSession | Decided by suggestions::rules::suggestion_next from the kept end. | suggestion_transactions::a_claim_repeats_only_an_aborted_transaction
pub(super) async fn end_attempt<T>(
    session: &mut ClientSession,
    applied: Result<Option<T>, ContextError>,
) -> AttemptEnd<T> {
    match applied {
        Ok(Some(written)) => SuggestionEnd::Sent(written, commit_transaction(session).await),
        Ok(None) => SuggestionEnd::Kept {
            unaborted: session.abort_guarded().await.err(),
        },
        Err(error) => {
            let _ = session.abort_guarded().await;
            match error {
                ContextError::Domain(error) => SuggestionEnd::Refused(error),
                ContextError::Driver(error) => driver_end(error),
            }
        }
    }
}
