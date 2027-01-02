use super::*;
use crate::store::account_erasure::retirement_deferral::schedule_late_mint_revocation;
use crate::store::sandbox_credentials::{credential_id, CredentialMaterial};
use crate::store::sandbox_mongo::{is_transient, transient_retry_delay, TRANSACTION_ATTEMPTS};
use cma_auth::auth::keys::valid_provider_key_id;
use cma_core_store::retained_provider_readback::{
    rejected_mint_rules::*, revive_issuance_rules::issued_row,
};
use mongodb::options::ReadConcern;

const KEY_ID: &str = "late_provider_key_id";
type KeepEnd = LateKeyEnd<Document, CredentialCustodyError, mongodb::error::Error>;

impl MongoSandboxCredentialStore {
    // formal: blocked — Retain a refused mint, or read a fresh snapshot after the handoff fails. | Awaited MongoDB driver | rejected_mint_bound qualifies the request and late_key_fallback preserves the failure unless the same snapshot proves custody. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests::late_mint_cleanup::restart::confirmed_handoff_abort_still_revokes_late_key_with_a_healthy_issuer
    pub(crate) async fn prepare_rejected_mint_revocation(
        &self,
        intent: &CredentialIssuance,
        material: &CredentialMaterial,
    ) -> Result<(), CredentialCustodyError> {
        validate(intent)?;
        let key = &material.authority.provider_key_id;
        if !rejected_mint_bound(MintedCredential {
            prepared: matches!(intent.identity, IssuanceIdentity::Prepared { .. }),
            state: mint_state(intent.state),
            sandboxes: (intent.sandbox_id.as_str(), material.sandbox_id.as_str()),
            owners: (intent.owner.as_str(), material.owner.as_str()),
            generations: (intent.generation, material.authority.generation),
            source: revive::issued_source(&material.source),
            key_valid: valid_provider_key_id(key),
        }) {
            return Err(corrupt());
        }
        let connection = material
            .github_route
            .as_ref()
            .map(|route| route.service_id.as_str());
        let Err(error) = self.retain_rejected_mint(intent, key, connection).await else {
            return Ok(());
        };

        // A handoff that could not be stored should still get the existing
        // inline cleanup when a single durable snapshot proves no acceptance.
        let mut snapshot = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let unaccepted = self
            .read_unaccepted_mint(&mut snapshot, intent, key, Some(ReadConcern::snapshot()))
            .await?
            .is_some();
        let error = late_key_fallback(unaccepted, error)?;
        tracing::warn!(sandbox_id = %intent.sandbox_id, operation_id = %intent.operation_id, error = %error,
            "late credential handoff failed; attempting inline revocation after custody verification");
        Ok(())
    }

    // formal: blocked — Run the bounded transaction attempts and read an unknown commit once. | Awaited MongoDB driver and Tokio | late_key_next selects the action, late_key_retry selects the retry, and issued_row requires the readback. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests::late_mint_cleanup::restart::confirmed_handoff_abort_still_revokes_late_key_with_a_healthy_issuer
    async fn retain_rejected_mint(
        &self,
        intent: &CredentialIssuance,
        key: &str,
        connection: Option<&str>,
    ) -> Result<(), CredentialCustodyError> {
        let mut tried = 0;
        loop {
            match late_key_next(self.try_rejected_mint(intent, key, connection).await) {
                LateKeyNext::Settled => return Ok(()),
                LateKeyNext::Again(error) => {
                    let Some(next) = late_key_retry(tried, TRANSACTION_ATTEMPTS) else {
                        return Err(unavailable(error));
                    };
                    tried = next;
                    tokio::time::sleep(transient_retry_delay(next)).await;
                }
                LateKeyNext::Refused(error) => return Err(error),
                LateKeyNext::Read { error, issuance } => {
                    let stored = self
                        .intents
                        .find_one(doc! { "$and": [issuance, exact_key(key)] })
                        .read_concern(ReadConcern::majority())
                        .await
                        .map_err(unavailable)?;
                    return issued_row(stored.map(|_| ()), error).map_err(unavailable);
                }
                LateKeyNext::Unavailable(error) => return Err(unavailable(error)),
            }
        }
    }

    // formal: blocked — Run one transaction and its stage, commit or abort. | Awaited MongoDB driver | late_key_next classifies the observed outcome before another attempt. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests::late_mint_cleanup::rejected_late_mint_revokes_once_and_leaves_no_active_key
    async fn try_rejected_mint(
        &self,
        intent: &CredentialIssuance,
        key: &str,
        connection: Option<&str>,
    ) -> KeepEnd {
        let mut session = match self.client.start_session().await {
            Ok(session) => session,
            Err(error) => {
                return LateKeyEnd::Driver {
                    transient: false,
                    error,
                }
            }
        };
        if let Err(error) = start_transaction(&mut session).await {
            return failed_before_commit(IssuanceWriteError::Driver(error));
        }
        match self
            .stage_rejected_mint(&mut session, intent, key, connection)
            .await
        {
            Ok(Some(issuance)) => LateKeyEnd::Sent {
                outcome: commit_transaction(&mut session).await,
                issuance,
            },
            Ok(None) => match session.abort_guarded().await {
                Ok(()) => LateKeyEnd::NoQueue,
                Err(error) => LateKeyEnd::Driver {
                    transient: false,
                    error,
                },
            },
            Err(error) => {
                let _ = session.abort_guarded().await;
                failed_before_commit(error)
            }
        }
    }

    // formal: blocked — Read the retiring parent and unaccepted issuance, then write and queue on the same session. | Awaited MongoDB driver | issued_row and late_key_stage select the writes and qualify the acknowledgements. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests::late_mint_cleanup::rejected_late_mint_revokes_once_and_leaves_no_active_key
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
        if issued_row(retiring, ()).is_err() {
            // No Retire seal can own a supplemental debt for this refusal.
            return Ok(None);
        }
        let unaccepted = self
            .read_unaccepted_mint(session, intent, key, None)
            .await?;
        let (record, retained) = issued_row(unaccepted, corrupt())?;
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
        if late_key_stage(updated.matched_count, None) != LateKeyStage::Queue {
            return Err(corrupt().into());
        }
        let database = self.client.database(&self.intents.namespace().db);
        let scheduled =
            schedule_late_mint_revocation(&database, session, &retained, key, connection_ref)
                .await
                .map_err(|error| match error {
                    ApplyError::Driver(error) => IssuanceWriteError::Driver(error),
                    ApplyError::Domain(error) => IssuanceWriteError::Custody(unavailable(error)),
                })?
                .is_some();
        if late_key_stage(updated.matched_count, Some(scheduled)) != LateKeyStage::Staged {
            return Err(corrupt().into());
        }
        Ok(Some(expected))
    }

    // formal: blocked — Read the same stored issuance and its possible replacement credential on one session. | Awaited MongoDB driver and BSON | late_key_free, rejected_issuance_matches and rejected_mint_custody decide whether the second read and inline revoke are allowed. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests::late_mint_cleanup::restart::confirmed_handoff_abort_still_revokes_late_key_with_a_healthy_issuer
    async fn read_unaccepted_mint(
        &self,
        session: &mut ClientSession,
        intent: &CredentialIssuance,
        key: &str,
        read_concern: Option<ReadConcern>,
    ) -> Result<Option<(Document, CredentialIssuance)>, IssuanceWriteError> {
        let mut options = mongodb::options::FindOneOptions::default();
        options.read_concern = read_concern;
        let row = self
            .intents
            .find_one(doc! { "_id": intent.sandbox_id.as_str() })
            .with_options(options.clone())
            .session(&mut *session)
            .await
            .map_err(IssuanceWriteError::Driver)?;
        let Some(row) = row
            .filter(|row| late_key_free(row.contains_key(KEY_ID), row.get_str(KEY_ID).ok(), key))
        else {
            return Ok(None);
        };
        let record = row.get_document("record").map_err(|_| corrupt())?.clone();
        let retained = decode(row)?;
        let same = rejected_issuance_matches(issuance_custody(&retained), issuance_custody(intent));
        if rejected_mint_custody(same, None) != MintCustody::ReadCredential {
            return Ok(None);
        }
        let stored = self
            .collection
            .find_one(doc! { "_id": credential_id(&intent.sandbox_id, intent.generation) })
            .with_options(options)
            .session(&mut *session)
            .await
            .map_err(IssuanceWriteError::Driver)?
            .is_some();
        if rejected_mint_custody(same, Some(stored)) != MintCustody::Unaccepted {
            return Ok(None);
        }
        Ok(Some((record, retained)))
    }
}

// formal: no decision — Borrow every stable field of the already decoded issuance.
fn issuance_custody(issuance: &CredentialIssuance) -> IssuanceCustody<'_> {
    IssuanceCustody {
        operation: &issuance.operation_id,
        sandbox: issuance.sandbox_id.as_str(),
        owner: issuance.owner.as_str(),
        generation: issuance.generation,
        request: match &issuance.identity {
            IssuanceIdentity::Prepared {
                provider_identity,
                request_digest,
            } => Some((provider_identity, request_digest)),
            IssuanceIdentity::LegacyUnobserved => None,
        },
        authority: issuance
            .owner_authority
            .as_ref()
            .map(|authority| IssuedGrant {
                grant: &authority.grant,
                scope: &authority.scope,
                granted_at_ms: authority.granted_at_ms,
                token_generation: authority.token_generation,
            }),
        holder: &issuance.original_holder,
        fence: issuance.original_fence,
        created_at: &issuance.created_at,
        state: mint_state(issuance.state),
    }
}

// formal: no decision — Copy the stored issuance tag to its corresponding rule tag.
fn mint_state(state: IssuanceState) -> LateMintState {
    match state {
        IssuanceState::Unknown => LateMintState::Unknown,
        IssuanceState::Accepted => LateMintState::Accepted,
    }
}

// formal: blocked — Classify the MongoDB retry label while retaining the original refusal value. | MongoDB driver error | late_key_next consumes the original error and its transient label. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests::late_mint_cleanup::rejected_late_mint_revokes_once_and_leaves_no_active_key
fn failed_before_commit(error: IssuanceWriteError) -> KeepEnd {
    match error {
        IssuanceWriteError::Driver(error) => LateKeyEnd::Driver {
            transient: is_transient(&error),
            error,
        },
        IssuanceWriteError::Custody(error) => LateKeyEnd::Refused(error),
    }
}

// formal: no decision — Build the existing exact scalar filter for this key.
fn exact_key(key: &str) -> Document {
    doc! { "$expr": { "$eq": ["$late_provider_key_id", { "$literal": key }] } }
}
