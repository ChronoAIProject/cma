//! How one title transaction ended.

use cma_kit_mongo::transactions::is_transient;
use layer2_core::sandbox::AgentTitleStoreError;
use mongodb::{bson::Timestamp, error::Error};

use super::write_errors::ApplyError;

#[doc(hidden)]
pub mod rules;

/// `S` is the answer of an attempt that wrote nothing and `W` what the others have written.
pub type AttemptEnd<S, W> = rules::TitleAttemptEnd<S, W, AgentTitleStoreError, Error, Timestamp>;

/// Name the end of an attempt that sent no commit.
// formal: blocked — Keep a refusal and ask the Kit whether the driver may try again. | MongoDB driver error | The verifier does not see the labels of the error; the test passes both kinds and a refusal. | title_claims::a_failure_before_the_commit_keeps_its_kind
pub fn failed_before_commit<S, W>(error: ApplyError) -> AttemptEnd<S, W> {
    match error {
        ApplyError::Domain(error) => AttemptEnd::Refused(error),
        ApplyError::Driver(error) => AttemptEnd::Driver {
            transient: is_transient(&error),
        },
    }
}
