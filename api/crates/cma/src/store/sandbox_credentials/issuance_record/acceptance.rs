use super::*;
use crate::store::sandbox_credentials::{custody_store_error, CredentialMaterial};
use crate::store::sandbox_mongo::{is_transient, transient_retry_delay, TRANSACTION_ATTEMPTS};

impl MongoSandboxCredentialStore {
    /// Returns false when the parent authority or the original intent refused the result.
    pub(crate) async fn accept_issued_credential(
        &self,
        sandbox: &Sandbox,
        authority: CredentialIssuanceFence<'_>,
        intent: &CredentialIssuance,
        material: &CredentialMaterial,
    ) -> Result<bool, CredentialCustodyError> {
        validate_admitted_issuance(sandbox, authority, intent)?;
        if material.sandbox_id != intent.sandbox_id
            || material.owner != intent.owner
            || material.authority.generation != intent.generation
            || !material.source.is_managed()
            || !material.matches_connection(sandbox)
        {
            return Err(corrupt());
        }

        let filter = doc! {
            "_id": sandbox.id.as_str(),
            "record": bson::serialize_to_document(intent).map_err(unavailable)?,
        };
        let mut accepted = intent.clone();
        accepted.state = IssuanceState::Accepted;
        let accepted = intent_document(&accepted)?;
        let material = self.document(material).map_err(custody_store_error)?;

        // Retries write the same provider result under the original authority.
        // The caller reconciles uncertain commits by reading exact custody.
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(transient_retry_delay(attempt)).await;
            }
            let started = async {
                let mut session = self.client.start_session().await?;
                start_transaction(&mut session).await?;
                Ok::<_, mongodb::error::Error>(session)
            }
            .await;
            let mut session = match started {
                Ok(session) => session,
                Err(error) if is_transient(&error) && attempt + 1 < TRANSACTION_ATTEMPTS => {
                    continue;
                }
                Err(error) => return Err(unavailable(error)),
            };
            let result = async {
                let guard = self
                    .write_admitted_issuance(&mut session, sandbox, authority, intent.generation)
                    .await?;
                if guard != TransitionOutcome::Applied {
                    return Ok(false);
                }
                let matched = self
                    .intents
                    .replace_one(filter.clone(), accepted.clone())
                    .session(&mut session)
                    .await
                    .map_err(IssuanceWriteError::Driver)?;
                if matched.matched_count != 1 {
                    return Ok(false);
                }
                self.collection
                    .insert_one(material.clone())
                    .session(&mut session)
                    .await
                    .map_err(IssuanceWriteError::Driver)?;
                Ok(true)
            }
            .await;
            let error = match result {
                Ok(true) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(true),
                    CommitOutcome::Retry(error) => error,
                    CommitOutcome::Failed(error) | CommitOutcome::Unknown(error) => {
                        return Err(unavailable(error));
                    }
                },
                Ok(false) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return Ok(false);
                }
                Err(IssuanceWriteError::Driver(error)) if is_transient(&error) => {
                    let _ = session.abort_guarded().await;
                    error
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(error.into());
                }
            };
            if attempt + 1 == TRANSACTION_ATTEMPTS {
                return Err(unavailable(error));
            }
        }
        unreachable!("credential acceptance has a nonzero transaction attempt limit")
    }
}
