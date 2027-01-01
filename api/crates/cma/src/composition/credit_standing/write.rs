//! Serialize standing writes with account deletion on the subject's existing fence.

use super::{clock, driver, CreditStanding};
use crate::store::{
    account_deletions, commit_transaction, is_confirmed_body_retry, start_transaction,
    transaction_terminal::GuardedTerminal as _, CommitOutcome,
};
use cma_notifications::{
    store::AutomaticNotifications,
    triggers::{AutomaticAction, AutomaticCause, AutomaticTrigger, AvailableAction},
};
use cma_usage::credit_standing::{StagedExhaustionNotice, StandingEvidence, StandingUpdate};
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
            let result: Result<Option<StandingUpdate>> = async {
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
                    StandingWrite::Hint(revision) => StandingUpdate::Stored(
                        store
                            .record_hint_in_session(&mut session, payer.as_str(), revision)
                            .await
                            .map_err(driver)?,
                    ),
                    StandingWrite::Answer(evidence) => {
                        let now_ms = clock()?;
                        if let Some(notices) = &self.exhaustion_notices {
                            let (outcome, notice) = store
                                .record_answer_for_notice_in_session(
                                    &mut session,
                                    payer.as_str(),
                                    evidence,
                                    now_ms,
                                )
                                .await
                                .map_err(driver)?;
                            if let Some(notice) = notice {
                                stage_credit_notice(notices, &mut session, notice).await?;
                            }
                            outcome
                        } else {
                            store
                                .record_answer_in_session(
                                    &mut session,
                                    payer.as_str(),
                                    evidence,
                                    now_ms,
                                )
                                .await
                                .map_err(driver)?
                        }
                    }
                };
                Ok(Some(outcome))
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

// formal: blocked — Stage one notice for the exact restricted payer and episode. | MongoDB session and Notifications writer | Pass the same issuer, service, payer and episode to the automatic trigger and action. | composition::credit_standing::tests::credit_exhaustion_notices_use_the_exact_episode_and_skip_wallet_holds
async fn stage_credit_notice(
    notices: &AutomaticNotifications,
    session: &mut mongodb::ClientSession,
    notice: StagedExhaustionNotice,
) -> Result<()> {
    let episode = notice.restricted_since_revision.to_string();
    let issuer = notice.issuer.as_str();
    let payer = notice.payer.as_str();
    let service = notice.service.as_str();
    notices
        .stage_automatic_notice(
            session,
            payer,
            AutomaticTrigger::CreditUsedUp {
                issuer,
                service,
                episode: &episode,
            },
            Some(AvailableAction {
                subject: payer,
                cause: AutomaticCause::ExhaustedCredit {
                    issuer,
                    service,
                    episode: &episode,
                },
                action: AutomaticAction::AddCredit,
            }),
        )
        .await
}
