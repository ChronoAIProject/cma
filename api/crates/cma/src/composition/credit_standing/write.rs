//! Serialize standing writes with account deletion on the subject's existing fence.

use super::{clock, driver, CreditStanding};
use crate::store::{
    account_deletions, commit_transaction, is_confirmed_body_retry, start_transaction,
    transaction_terminal::GuardedTerminal as _, CommitOutcome,
};
use cma_usage::credit_standing::{StandingEvidence, StandingUpdate};
use layer2_core::SubjectId;
use mongodb::error::{Error, Result};

const ATTEMPTS: usize = 5;

#[derive(Clone, Copy)]
pub(super) enum StandingWrite {
    Hint(u64),
    Answer(StandingEvidence),
}

impl CreditStanding {
    pub(super) async fn write_for_payer(
        &self,
        payer: &SubjectId,
        proposed: StandingWrite,
    ) -> Result<Option<StandingUpdate>> {
        let client = self.database.client();
        let store = self.store(&self.database);
        for _ in 0..ATTEMPTS {
            let mut session = client.start_session().await?;
            start_transaction(&mut session).await?;
            let result = async {
                if !account_deletions::fence_credit_standing_write(
                    &self.database,
                    payer,
                    &mut session,
                )
                .await?
                {
                    return Ok(None);
                }
                let outcome = match proposed {
                    StandingWrite::Hint(revision) => store
                        .record_hint_in_session(&mut session, payer.as_str(), revision)
                        .await
                        .map(StandingUpdate::Stored),
                    StandingWrite::Answer(evidence) => {
                        store
                            .record_answer_in_session(
                                &mut session,
                                payer.as_str(),
                                evidence,
                                clock()?,
                            )
                            .await
                    }
                };
                outcome.map(Some).map_err(driver)
            }
            .await;
            match result {
                Ok(Some(outcome)) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(Some(outcome)),
                    CommitOutcome::Retry(_) => continue,
                    CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                        return Err(error)
                    }
                },
                Ok(None) => {
                    session.abort_guarded().await?;
                    return Ok(None);
                }
                Err(error) => {
                    session.abort_guarded().await?;
                    if !is_confirmed_body_retry(&error) {
                        return Err(error);
                    }
                }
            }
        }
        Err(Error::custom(
            "credit standing transaction retries exhausted",
        ))
    }
}
