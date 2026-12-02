//! Validated persistence representation for credential issuance obligations.
use crate::sandbox::worker::credential_rotation::CredentialIssuanceFence;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::{CredentialCustodyError, CredentialIssuance, IssuanceIdentity, IssuanceState};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::sandbox_transactions::{ApplyError, ReviveIssuanceDisposition};
use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::Sandbox;
use layer2_core::seconds_from_rfc3339;
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;

use super::{custody_store_error, CredentialMaterial, MongoSandboxCredentialStore};

mod create;

pub(super) fn decode(row: Document) -> Result<CredentialIssuance, CredentialCustodyError> {
    if row.get_i64("document_schema_version").ok() != Some(1) {
        return Err(corrupt());
    }
    let intent: CredentialIssuance =
        mongodb::bson::deserialize_from_bson(row.get("record").cloned().ok_or_else(corrupt)?)
            .map_err(|_| corrupt())?;
    validate(&intent)?;
    if row.get_str("_id").ok() != Some(intent.sandbox_id.as_str()) {
        return Err(corrupt());
    }
    Ok(intent)
}

pub(super) fn validate(intent: &CredentialIssuance) -> Result<(), CredentialCustodyError> {
    let digest = |value: &str| {
        value.len() == 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    let operation_id_valid = intent
        .operation_id
        .strip_prefix("mint_")
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        || digest(&intent.operation_id);
    if !operation_id_valid
        || intent.generation == 0
        || intent.original_holder.is_empty()
        || intent.original_fence == 0
        || match &intent.identity {
            IssuanceIdentity::Prepared {
                provider_identity,
                request_digest,
            } => !digest(provider_identity) || !digest(request_digest),
            IssuanceIdentity::LegacyUnobserved => {
                intent.state != IssuanceState::Unknown || intent.owner_authority.is_some()
            }
        }
        || intent
            .owner_authority
            .is_some_and(|version| version.granted_at_ms == 0)
        || seconds_from_rfc3339(&intent.created_at).is_none()
        || seconds_from_rfc3339(&intent.next_check_at).is_none()
    {
        return Err(corrupt());
    }
    Ok(())
}

fn corrupt() -> CredentialCustodyError {
    CredentialCustodyError::Corrupt("credential issuance custody refused".into())
}

impl MongoSandboxCredentialStore {
    #[cfg(test)]
    pub(crate) async fn seed_managed_material_fixture(&self, material: &CredentialMaterial) {
        assert!(material.source.is_managed());
        let document = self.document(material).unwrap();
        self.collection.insert_one(document).await.unwrap();
    }

    #[cfg(test)]
    pub(crate) async fn open_maintenance_fixture(client: &mongodb::Client, database: &str) -> Self {
        let key = crate::store::AuthEncryptionKey::from_base64(
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .unwrap();
        Self::open(client, database, "credential-maintenance-fixture", &key)
            .await
            .unwrap()
    }

    /// Read original issuance evidence in the caller's R3 transaction.
    pub(crate) async fn revive_issuance_for_rollback(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        generation: u64,
    ) -> Result<ReviveIssuanceDisposition, ApplyError> {
        use layer2_core::sandbox::store::SandboxStoreError;
        let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
        if ctx.sandbox_id != sandbox.id
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
            || sandbox.credential.next_generation() != Some(generation)
            || !sandbox.credential.source.is_managed()
        {
            return Err(conflict());
        }
        let condition = revive_credential_condition(sandbox, generation)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        let phase = crate::store::work_schema::sandbox_phase_filter(
            "reviving",
            ctx,
            OpExecPhase::FencingRollback,
            true,
        )
        .map_err(ApplyError::Domain)?;
        let parent = self
            .sandboxes
            .find_one(doc! { "$and": [phase, condition] })
            .projection(doc! { "credential_issuance_fence": 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let row = self
            .intents
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let Some(row) = row else {
            return match parent.get("credential_issuance_fence") {
                None | Some(bson::Bson::Int64(0)) | Some(bson::Bson::Int32(0)) => {
                    Ok(ReviveIssuanceDisposition::NoDispatch)
                }
                _ => Err(conflict()),
            };
        };
        let intent = decode(row)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        if intent.owner != sandbox.owner || intent.sandbox_id != sandbox.id {
            return Err(conflict());
        }
        if intent.generation < generation {
            return Ok(ReviveIssuanceDisposition::NoDispatch);
        }
        let key = ctx.keys().credential_issuance_key();
        if intent.generation != generation
            || intent.operation_id != key.as_str()
            || intent.original_fence != ctx.lease.originating_fence()
        {
            return Err(conflict());
        }
        let IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } = intent.identity
        else {
            return Err(conflict());
        };
        match intent.state {
            IssuanceState::Unknown => Ok(ReviveIssuanceDisposition::Unknown {
                mint_op_id: intent.operation_id,
                provider_identity,
                request_digest,
            }),
            IssuanceState::Accepted => {
                let material = self
                    .collection
                    .find_one(doc! { "_id": super::credential_id(&sandbox.id, generation) })
                    .session(session)
                    .await
                    .map_err(ApplyError::Driver)?
                    .ok_or_else(conflict)?;
                if material.owner != sandbox.owner.as_str()
                    || material.sandbox_id != sandbox.id.as_str()
                    || material.generation != i64::try_from(generation).map_err(|_| conflict())?
                    || material.source != sandbox.credential.source
                    || !crate::auth::keys::valid_provider_key_id(&material.provider_key_id)
                {
                    return Err(conflict());
                }
                Ok(ReviveIssuanceDisposition::Accepted {
                    provider_identity,
                    provider_key_id: material.provider_key_id,
                })
            }
        }
    }

    pub(crate) async fn reserve_issued_credential(
        &self,
        sandbox: &Sandbox,
        authority: CredentialIssuanceFence<'_>,
        intent: &CredentialIssuance,
    ) -> Result<bool, CredentialCustodyError> {
        validate_admitted_issuance(sandbox, authority, intent)?;
        let mut session = self
            .begin_admitted_issuance(sandbox, authority, intent.generation)
            .await?;
        let result = async {
            if let CredentialIssuanceFence::Create(ctx) = authority {
                if !self.reserve_create_guard(&mut session, ctx, intent).await? {
                    return Ok(false);
                }
            }
            let existing = self
                .intents
                .find_one(doc! { "_id": sandbox.id.as_str() })
                .session(&mut session)
                .await
                .map_err(unavailable)?;
            let filter = if let Some(existing) = existing {
                let previous = decode(existing)?;
                if previous.owner != sandbox.owner
                    || previous.generation > sandbox.credential.key_generation
                    || previous.generation >= intent.generation
                    || previous.operation_id == intent.operation_id
                {
                    return Ok(false);
                }
                if previous.state == IssuanceState::Unknown {
                    let database = self.client.database(&self.sandboxes.namespace().db);
                    if !crate::store::sandbox_transactions::settled_revive_mint(
                        &database,
                        &mut session,
                        &previous,
                    )
                    .await?
                    {
                        return Ok(false);
                    }
                }
                doc! { "_id": sandbox.id.as_str(), "record.operation_id": previous.operation_id }
            } else {
                let row = self
                    .sandboxes
                    .find_one(doc! { "_id": sandbox.id.as_str() })
                    .projection(doc! { "credential_issuance_fence": 1 })
                    .session(&mut session)
                    .await
                    .map_err(unavailable)?
                    .ok_or_else(corrupt)?;
                if row.get_i64("credential_issuance_fence").ok() != Some(1) {
                    return Err(corrupt());
                }
                doc! { "_id": sandbox.id.as_str(), "record": { "$exists": false } }
            };
            crate::store::work_schema::floor::retain_rows(
                &self.collection.clone_with_type::<Document>(),
                &mut session,
            )
            .await
            .map_err(unavailable)?;
            let result = self
                .intents
                .replace_one(filter, intent_document(intent)?)
                .upsert(true)
                .session(&mut session)
                .await
                .map_err(unavailable)?;
            Ok(result.matched_count == 1 || result.upserted_id.is_some())
        }
        .await;
        if matches!(result, Ok(false)) {
            use crate::store::transaction_terminal::GuardedTerminal as _;
            session.abort_guarded().await.map_err(unavailable)?;
            return Ok(false);
        }
        finish_issuance(&mut session, result).await
    }

    pub(crate) async fn accept_issued_credential(
        &self,
        sandbox: &Sandbox,
        authority: CredentialIssuanceFence<'_>,
        intent: &CredentialIssuance,
        material: &CredentialMaterial,
    ) -> Result<(), CredentialCustodyError> {
        validate_admitted_issuance(sandbox, authority, intent)?;
        if material.sandbox_id != intent.sandbox_id
            || material.owner != intent.owner
            || material.authority.generation != intent.generation
            || !material.source.is_managed()
            || !material.matches_connection(sandbox)
        {
            return Err(corrupt());
        }
        let mut accepted = intent.clone();
        accepted.state = IssuanceState::Accepted;
        let material = self.document(material).map_err(custody_store_error)?;
        let mut session = self
            .begin_admitted_issuance(sandbox, authority, intent.generation)
            .await?;
        let result = async {
            let matched = self
                .intents
                .replace_one(
                    doc! {
                        "_id": sandbox.id.as_str(),
                        "record": bson::serialize_to_document(intent).map_err(unavailable)?,
                    },
                    intent_document(&accepted)?,
                )
                .session(&mut session)
                .await
                .map_err(unavailable)?;
            if matched.matched_count != 1 {
                return Err(corrupt());
            }
            self.collection
                .insert_one(material)
                .session(&mut session)
                .await
                .map_err(unavailable)?;
            Ok(())
        }
        .await;
        finish_issuance(&mut session, result).await
    }

    async fn begin_admitted_issuance(
        &self,
        sandbox: &Sandbox,
        authority: CredentialIssuanceFence<'_>,
        generation: u64,
    ) -> Result<ClientSession, CredentialCustodyError> {
        let (status, write_fence, predicate) = match authority {
            CredentialIssuanceFence::Create(ctx) => (
                "provisioning",
                Some(ctx.lease.op_fence),
                create::create_credential_condition(sandbox, ctx)?,
            ),
            CredentialIssuanceFence::Revive(ctx) => {
                let phase = crate::store::work_schema::sandbox_phase_filter(
                    "reviving",
                    ctx,
                    OpExecPhase::Executing,
                    true,
                )
                .map_err(unavailable)?;
                (
                    "reviving",
                    Some(ctx.lease.op_fence),
                    doc! { "$and": [
                        phase,
                        revive_credential_condition(sandbox, generation)?,
                        doc! { "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] } },
                    ] },
                )
            }
            CredentialIssuanceFence::Active(grant) => {
                let (fence, predicate) =
                    crate::store::work_schema::credential_maintenance::active_grant_filter(
                        sandbox, grant,
                    )
                    .map_err(unavailable)?;
                ("active", fence, predicate)
            }
        };
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let mutation = doc! { "$inc": { "credential_issuance_fence": 1_i64 } };
        let outcome = match write_fence {
            Some(fence) => {
                transition_with_fence_where(
                    &self.sandboxes,
                    &mut session,
                    sandbox.id.as_str(),
                    fence,
                    status,
                    predicate,
                    mutation,
                )
                .await
            }
            None => {
                crate::store::work_schema::credential_maintenance::write_active_credential(
                    &self.sandboxes,
                    &mut session,
                    sandbox.id.as_str(),
                    None,
                    predicate,
                    mutation,
                )
                .await
            }
        };
        match outcome {
            Ok(TransitionOutcome::Applied) => Ok(session),
            result => {
                use crate::store::transaction_terminal::GuardedTerminal as _;
                let _ = session.abort_guarded().await;
                match result {
                    Err(error) => Err(unavailable(error)),
                    Ok(_) => Err(corrupt()),
                }
            }
        }
    }
}

fn revive_credential_condition(
    sandbox: &Sandbox,
    generation: u64,
) -> Result<Document, CredentialCustodyError> {
    let credential = &sandbox.credential;
    let scope_sha256 = layer2_core::profiles::content_digest(&(
        &credential.source,
        credential.effective_reaches(),
        credential.selected_connection(),
        credential.service_access_generation_floor(),
    ))
    .map_err(unavailable)?;
    let admitted = doc! {
        "generation": i64::try_from(generation).map_err(unavailable)?,
        "scope_sha256": scope_sha256,
    };
    Ok(doc! {
        "owner": sandbox.owner.as_str(),
        "record.credential": bson::serialize_to_document(credential).map_err(unavailable)?,
        "$expr": { "$eq": ["$op_revive_credential_renewal", { "$literal": admitted }] },
    })
}

fn validate_admitted_issuance(
    sandbox: &Sandbox,
    authority: CredentialIssuanceFence<'_>,
    intent: &CredentialIssuance,
) -> Result<(), CredentialCustodyError> {
    validate(intent)?;
    let (key, fence, member) = match authority {
        CredentialIssuanceFence::Create(ctx) if create::is_create(sandbox, ctx, intent) => (
            ctx.keys().credential_issuance_key(),
            ctx.lease.originating_fence(),
            ctx.lease.owner_member.as_str(),
        ),
        CredentialIssuanceFence::Revive(ctx)
            if ctx.lease.op_kind == MajorOpKind::ReviveSandbox
                && ctx.lease.phase == OpExecPhase::Executing
                && ctx.sandbox_id == sandbox.id =>
        {
            (
                ctx.keys().credential_issuance_key(),
                ctx.lease.originating_fence(),
                ctx.lease.owner_member.as_str(),
            )
        }
        CredentialIssuanceFence::Active(grant) => (
            grant
                .effect_keys(sandbox, intent.generation)
                .map_err(unavailable)?
                .credential_issuance_key(),
            u64::try_from(grant.write_fence).map_err(unavailable)?,
            grant.member.as_str(),
        ),
        _ => return Err(corrupt()),
    };
    if intent.sandbox_id != sandbox.id
        || intent.owner != sandbox.owner
        || !sandbox.credential.source.is_managed()
        || intent.operation_id != key.as_str()
        || intent.original_fence != fence
        || intent.original_holder != member
        || intent.state != IssuanceState::Unknown
        || !matches!(intent.identity, IssuanceIdentity::Prepared { .. })
        || sandbox.credential.next_generation() != Some(intent.generation)
    {
        return Err(corrupt());
    }
    Ok(())
}

fn intent_document(intent: &CredentialIssuance) -> Result<Document, CredentialCustodyError> {
    Ok(doc! {
        "_id": intent.sandbox_id.as_str(),
        "document_schema_version": 1_i64,
        "record": bson::serialize_to_document(intent).map_err(unavailable)?,
    })
}

async fn finish_issuance<T>(
    session: &mut ClientSession,
    result: Result<T, CredentialCustodyError>,
) -> Result<T, CredentialCustodyError> {
    let value = match result {
        Ok(value) => value,
        Err(error) => {
            use crate::store::transaction_terminal::GuardedTerminal as _;
            let _ = session.abort_guarded().await;
            return Err(error);
        }
    };
    match commit_transaction(session).await {
        CommitOutcome::Committed => Ok(value),
        CommitOutcome::Retry(error)
        | CommitOutcome::Failed(error)
        | CommitOutcome::Unknown(error) => Err(unavailable(error)),
    }
}

fn unavailable(error: impl std::fmt::Display) -> CredentialCustodyError {
    CredentialCustodyError::Unavailable(error.to_string())
}
