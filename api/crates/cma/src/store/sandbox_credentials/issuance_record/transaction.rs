use super::*;
use crate::store::sandbox_mongo::{transient_retry_delay, TRANSACTION_ATTEMPTS};
use std::future::Future;

pub(super) enum AdmittedIssuanceStep {
    Commit,
    Refuse,
    AuthorityRefused,
}

pub(super) trait AdmittedIssuanceBody: Send {
    fn execute(
        &mut self,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<bool, IssuanceWriteError>> + Send;
}

trait AdmittedIssuanceDriver: Send {
    type Session: Send;

    fn begin_measurement(&self) -> Option<Transaction>;

    fn start(
        &mut self,
    ) -> impl Future<Output = Result<Self::Session, mongodb::error::Error>> + Send;

    fn apply(
        &mut self,
        session: &mut Self::Session,
    ) -> impl Future<Output = Result<AdmittedIssuanceStep, IssuanceWriteError>> + Send;

    fn abort(
        &mut self,
        session: &mut Self::Session,
        measurement: Option<Transaction>,
        outcome: TransactionOutcome,
    ) -> impl Future<Output = mongodb::error::Result<()>> + Send;

    fn commit(&mut self, session: &mut Self::Session)
        -> impl Future<Output = CommitOutcome> + Send;

    fn authority_refused(&self) -> CredentialCustodyError;
}

struct MongoAdmittedIssuanceDriver<'a, B, E> {
    store: &'a MongoSandboxCredentialStore,
    sandbox: &'a Sandbox,
    authority: CredentialIssuanceFence<'a>,
    generation: u64,
    body: B,
    authority_refused: E,
}

impl<'a, B, E> AdmittedIssuanceDriver for MongoAdmittedIssuanceDriver<'a, B, E>
where
    B: AdmittedIssuanceBody,
    E: Fn() -> CredentialCustodyError + Send,
{
    type Session = ClientSession;

    fn begin_measurement(&self) -> Option<Transaction> {
        match self.authority {
            CredentialIssuanceFence::Create(ctx) | CredentialIssuanceFence::Revive(ctx) => Some(
                Transaction::begin(ctx.lease.op_kind, TransactionPhase::Admission),
            ),
            CredentialIssuanceFence::Active(_) => None,
        }
    }

    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error> {
        let mut session = self.store.client.start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }

    async fn apply(
        &mut self,
        session: &mut Self::Session,
    ) -> Result<AdmittedIssuanceStep, IssuanceWriteError> {
        // Stage the intent before writing the parent so reads and preparation
        // cannot block its heartbeat. Authority refusal aborts both writes.
        if !self.body.execute(session).await? {
            return Ok(AdmittedIssuanceStep::Refuse);
        }
        match self
            .store
            .write_admitted_issuance(session, self.sandbox, self.authority, self.generation)
            .await?
        {
            TransitionOutcome::Applied => Ok(AdmittedIssuanceStep::Commit),
            TransitionOutcome::StaleFence | TransitionOutcome::Superseded => {
                Ok(AdmittedIssuanceStep::AuthorityRefused)
            }
        }
    }

    async fn abort(
        &mut self,
        session: &mut Self::Session,
        measurement: Option<Transaction>,
        outcome: TransactionOutcome,
    ) -> mongodb::error::Result<()> {
        abort_attempt(session, measurement, outcome).await
    }

    async fn commit(&mut self, session: &mut Self::Session) -> CommitOutcome {
        commit_transaction(session).await
    }

    fn authority_refused(&self) -> CredentialCustodyError {
        (self.authority_refused)()
    }
}

pub(super) async fn run_admitted_issuance<B, E>(
    store: &MongoSandboxCredentialStore,
    sandbox: &Sandbox,
    authority: CredentialIssuanceFence<'_>,
    generation: u64,
    authority_refused: E,
    body: B,
) -> Result<bool, CredentialCustodyError>
where
    B: AdmittedIssuanceBody,
    E: Fn() -> CredentialCustodyError + Send,
{
    let mut driver = MongoAdmittedIssuanceDriver {
        store,
        sandbox,
        authority,
        generation,
        body,
        authority_refused,
    };
    run_admitted_issuance_tx(&mut driver).await
}

async fn run_admitted_issuance_tx<D: AdmittedIssuanceDriver>(
    driver: &mut D,
) -> Result<bool, CredentialCustodyError> {
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
        }
        let measurement = driver.begin_measurement();
        let mut session = match driver.start().await {
            Ok(session) => session,
            Err(error) => {
                let transient = is_transient(&error);
                finish_measurement(
                    measurement,
                    if transient {
                        TransactionOutcome::Aborted
                    } else {
                        TransactionOutcome::Unconfirmed
                    },
                );
                if transient && attempt + 1 < TRANSACTION_ATTEMPTS {
                    continue;
                }
                return Err(unavailable(error));
            }
        };
        let error = match driver.apply(&mut session).await {
            Ok(AdmittedIssuanceStep::Commit) => match driver.commit(&mut session).await {
                CommitOutcome::Committed => {
                    finish_measurement(measurement, TransactionOutcome::Committed);
                    return Ok(true);
                }
                CommitOutcome::Retry(error) => {
                    finish_measurement(measurement, TransactionOutcome::Aborted);
                    error
                }
                // Never retry Unknown: ambiguous commits fail closed to custody
                // reconciliation rather than risking duplicate external mints.
                CommitOutcome::Failed(error) | CommitOutcome::Unknown(error) => {
                    finish_measurement(measurement, TransactionOutcome::Unconfirmed);
                    return Err(unavailable(error));
                }
            },
            Ok(AdmittedIssuanceStep::Refuse) => {
                driver
                    .abort(&mut session, measurement, TransactionOutcome::Refused)
                    .await
                    .map_err(unavailable)?;
                return Ok(false);
            }
            Ok(AdmittedIssuanceStep::AuthorityRefused) => {
                let _ = driver
                    .abort(&mut session, measurement, TransactionOutcome::Refused)
                    .await;
                return Err(driver.authority_refused());
            }
            Err(IssuanceWriteError::Driver(error)) if is_transient(&error) => {
                let _ = driver
                    .abort(&mut session, measurement, TransactionOutcome::Aborted)
                    .await;
                error
            }
            Err(error) => {
                let _ = driver
                    .abort(&mut session, measurement, TransactionOutcome::Unconfirmed)
                    .await;
                return Err(error.into());
            }
        };
        if attempt + 1 == TRANSACTION_ATTEMPTS {
            return Err(unavailable(error));
        }
    }
    unreachable!("admitted credential issuance has a nonzero transaction attempt limit")
}

fn finish_measurement(measurement: Option<Transaction>, outcome: TransactionOutcome) {
    if let Some(measurement) = measurement {
        measurement.finish(outcome);
    }
}

#[cfg(test)]
#[path = "transaction_tests.rs"]
mod tests;
