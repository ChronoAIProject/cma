//! Execute ordered command writes and classify the driver's acknowledgements.

use mongodb::{
    error::{Error, ErrorKind},
    options::WriteModel,
    results::VerboseBulkWriteResult,
    Client, ClientSession,
};

pub mod rules;

/// Only an unsupported command allows sequential fallback in this transaction.
// formal: core — Execute one ordered driver call and reuse the supplied session on a supported fallback. | command_bulk_reservation::rules::sequential_fallback
pub async fn try_ordered_writes(
    client: &Client,
    models: Vec<WriteModel>,
    session: &mut ClientSession,
) -> Result<Option<VerboseBulkWriteResult>, Error> {
    match client
        .bulk_write(models)
        .ordered(true)
        .verbose_results()
        .session(session)
        .await
    {
        Ok(result) => Ok(Some(result)),
        Err(error) if is_bulk_write_unsupported(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

// formal: core — Convert the driver error to the exact fallback category. | command_bulk_reservation::rules::sequential_fallback
fn is_bulk_write_unsupported(error: &Error) -> bool {
    let failure = match error.kind.as_ref() {
        ErrorKind::IncompatibleServer { .. } => rules::BulkFailure::IncompatibleServer,
        ErrorKind::Command(error) => rules::BulkFailure::Command(error.code),
        _ => rules::BulkFailure::Other,
    };
    rules::sequential_fallback(failure)
}
