use super::*;

pub(super) async fn finish_issuance(
    session: &mut ClientSession,
    measurement: Option<Transaction>,
    result: Result<bool, CredentialCustodyError>,
) -> Result<bool, CredentialCustodyError> {
    match result {
        Ok(true) => {}
        Ok(false) => {
            abort_attempt(session, measurement, TransactionOutcome::Refused)
                .await
                .map_err(unavailable)?;
            return Ok(false);
        }
        Err(error) => {
            let _ = abort_attempt(session, measurement, TransactionOutcome::Unconfirmed).await;
            return Err(error);
        }
    }
    let (result, outcome) = match commit_transaction(session).await {
        CommitOutcome::Committed => (Ok(true), TransactionOutcome::Committed),
        CommitOutcome::Retry(error) => (Err(unavailable(error)), TransactionOutcome::Aborted),
        CommitOutcome::Failed(error) | CommitOutcome::Unknown(error) => {
            (Err(unavailable(error)), TransactionOutcome::Unconfirmed)
        }
    };
    finish_measurement(measurement, outcome);
    result
}

pub(super) fn finish_measurement(measurement: Option<Transaction>, outcome: TransactionOutcome) {
    if let Some(measurement) = measurement {
        measurement.finish(outcome);
    }
}
