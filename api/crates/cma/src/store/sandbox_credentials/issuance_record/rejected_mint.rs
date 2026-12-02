use super::*;
use crate::store::account_erasure::retirement_deferral::schedule_late_mint_revocation;
use crate::store::sandbox_credentials::{credential_id, CredentialMaterial};
use crate::store::sandbox_mongo::{is_transient, transient_retry_delay, TRANSACTION_ATTEMPTS};
use cma_am_auth::auth::keys::valid_provider_key_id;
use mongodb::options::ReadConcern;

const KEY_ID: &str = "late_provider_key_id";

impl MongoSandboxCredentialStore {
    pub(crate) async fn retain_rejected_mint(
        &self,
        intent: &CredentialIssuance,
        material: &CredentialMaterial,
    ) -> Result<(), CredentialCustodyError> {
        validate(intent)?;
        let key = &material.authority.provider_key_id;
        if !matches!(intent.identity, IssuanceIdentity::Prepared { .. })
            || intent.state != IssuanceState::Unknown
            || material.sandbox_id != intent.sandbox_id
            || material.owner != intent.owner
            || material.authority.generation != intent.generation
            || !material.source.is_managed()
            || !valid_provider_key_id(key)
        {
            return Err(corrupt());
        }
        let connection = material
            .github_route
            .as_ref()
            .map(|route| route.service_id.as_str());
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(transient_retry_delay(attempt)).await;
            }
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            if let Err(error) = start_transaction(&mut session).await {
                if is_transient(&error) && attempt + 1 < TRANSACTION_ATTEMPTS {
                    continue;
                }
                return Err(unavailable(error));
            }
            let error = match self
                .stage_rejected_mint(&mut session, intent, key, connection)
                .await
            {
                Ok(Some(expected)) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(()),
                    CommitOutcome::Retry(error) => error,
                    CommitOutcome::Failed(error) => return Err(unavailable(error)),
                    CommitOutcome::Unknown(error) => {
                        // This marker and the singleton Key debt commit together.
                        return self
                            .intents
                            .find_one(doc! { "$and": [expected, exact_key(key)] })
                            .read_concern(ReadConcern::majority())
                            .await
                            .map_err(unavailable)?
                            .map(|_| ())
                            .ok_or_else(|| unavailable(error));
                    }
                },
                Ok(None) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return Ok(());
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
        unreachable!("rejected mint retention has a nonzero transaction attempt limit")
    }

    async fn stage_rejected_mint(
        &self,
        session: &mut ClientSession,
        intent: &CredentialIssuance,
        key: &str,
        connection_ref: Option<&str>,
    ) -> Result<Option<Document>, IssuanceWriteError> {
        let retiring = self
            .sandboxes
            .find_one(doc! {
                "_id": intent.sandbox_id.as_str(), "owner": intent.owner.as_str(),
                "status": { "$in": ["retiring", "retired"] },
            })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(IssuanceWriteError::Driver)?;
        if retiring.is_none() {
            // No Retire seal can own a supplemental debt for this refusal.
            return Ok(None);
        }
        let row = self
            .intents
            .find_one(doc! { "_id": intent.sandbox_id.as_str() })
            .session(&mut *session)
            .await
            .map_err(IssuanceWriteError::Driver)?
            .ok_or_else(corrupt)?;
        let record = row.get_document("record").map_err(|_| corrupt())?.clone();
        let retained = decode(row)?;
        let mut original = intent.clone();
        original.next_check_at.clone_from(&retained.next_check_at);
        if retained != original
            || self
                .collection
                .find_one(doc! { "_id": credential_id(&intent.sandbox_id, intent.generation) })
                .session(&mut *session)
                .await
                .map_err(IssuanceWriteError::Driver)?
                .is_some()
        {
            return Err(corrupt().into());
        }
        let expected = doc! {
            "_id": intent.sandbox_id.as_str(), "document_schema_version": 1_i64,
            "$expr": { "$eq": ["$record", { "$literal": record }] },
        };
        let updated = self
            .intents
            .update_one(
                doc! { "$and": [expected.clone(), doc! { "$or": [
                    doc! { (KEY_ID): { "$exists": false } },
                    exact_key(key),
                ] }] },
                doc! { "$set": { (KEY_ID): key } },
            )
            .session(&mut *session)
            .await
            .map_err(IssuanceWriteError::Driver)?;
        if updated.matched_count != 1 {
            return Err(corrupt().into());
        }
        let database = self.client.database(&self.intents.namespace().db);
        if schedule_late_mint_revocation(&database, session, &retained, key, connection_ref)
            .await
            .map_err(|error| match error {
                ApplyError::Driver(error) => IssuanceWriteError::Driver(error),
                ApplyError::Domain(error) => IssuanceWriteError::Custody(unavailable(error)),
            })?
            .is_none()
        {
            return Err(corrupt().into());
        }
        Ok(Some(expected))
    }
}

fn exact_key(key: &str) -> Document {
    doc! { "$expr": { "$eq": ["$late_provider_key_id", { "$literal": key }] } }
}
