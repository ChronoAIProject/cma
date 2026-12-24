//! Definitions that move to `cma-core-store`.

use super::*;

/// Start a session and `reader`'s snapshot transaction on it. `None`: a
/// transient failure ended this attempt; take another within the budget.
pub(in super::super) async fn open(
    client: &mongodb::Client,
    reader: &'static str,
) -> Result<Option<ClientSession>, Error> {
    let mut session = client.start_session().await?;
    Ok(match start(&mut session, reader).await? {
        ReadStart::Started => Some(session),
        ReadStart::Retry => None,
    })
}

/// Start `reader`'s snapshot transaction on `session`.
pub(in super::super) async fn start(
    session: &mut ClientSession,
    reader: &'static str,
) -> Result<ReadStart, Error> {
    let Err(failure) = start_transaction_with_phase(session, WorkFenceAbort::BestEffort).await
    else {
        return Ok(ReadStart::Started);
    };
    tracing::warn!(
        parent: None,
        reader,
        phase = failure.phase,
        driver_code = driver_code(&failure.error),
        transient = is_transient(&failure.error),
        "authorization read transaction did not start"
    );
    after_failed_start(failure.error)
}
