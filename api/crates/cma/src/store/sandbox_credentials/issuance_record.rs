//! Validated persistence representation for credential issuance obligations.
use crate::sandbox::worker::credential_rotation::CredentialIssuanceFence;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::{CredentialCustodyError, CredentialIssuance, IssuanceIdentity, IssuanceState};
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, CommitOutcome,
};
use crate::store::sandbox_transactions::{abort_attempt, ApplyError, ReviveIssuanceDisposition};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::telemetry::work::lifecycle::{Transaction, TransactionOutcome, TransactionPhase};
use cma_am_mongo_primitives::guarded::{
    transition_with_fence_where, GuardedWriteError, TransitionOutcome,
};
use cma_core_store::retained_provider_readback::revive_issuance_rules::{
    after_revive_issuance, issued_row, rollback_reads_mint, sealed_mint_custody,
    IssuedCredentialSource, IssuedRepositoryAccess, ReviveIssuanceAction, RolledBackRevive,
    StoredReviveMint,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{RepositoryCredentialRequirement, Sandbox, SandboxCredentialSource};
use layer2_core::seconds_from_rfc3339;
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;

use super::retirement_identity::{valid_issuance_digest, valid_issuance_mint_id};
#[cfg(test)]
use super::CredentialMaterial;
use super::MongoSandboxCredentialStore;

mod acceptance;
mod create;
mod rejected_mint;
mod revive;
#[cfg(test)]
mod revive_tests;
mod transaction;
use revive::issued_source;
use transaction::{run_admitted_issuance, AdmittedIssuanceBody};

enum IssuanceWriteError {
    Custody(CredentialCustodyError),
    Driver(mongodb::error::Error),
}

impl From<CredentialCustodyError> for IssuanceWriteError {
    fn from(error: CredentialCustodyError) -> Self {
        Self::Custody(error)
    }
}

impl From<GuardedWriteError> for IssuanceWriteError {
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Driver(error),
            GuardedWriteError::Invalid(message) => Self::Custody(unavailable(message)),
        }
    }
}

impl From<IssuanceWriteError> for CredentialCustodyError {
    fn from(error: IssuanceWriteError) -> Self {
        match error {
            IssuanceWriteError::Custody(error) => error,
            IssuanceWriteError::Driver(error) => unavailable(error),
        }
    }
}

pub(in crate::store) fn decode(
    row: Document,
) -> Result<CredentialIssuance, CredentialCustodyError> {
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
    if !valid_issuance_mint_id(&intent.operation_id)
        || intent.generation == 0
        || intent.original_holder.is_empty()
        || intent.original_fence == 0
        || match &intent.identity {
            IssuanceIdentity::Prepared {
                provider_identity,
                request_digest,
            } => {
                !valid_issuance_digest(provider_identity) || !valid_issuance_digest(request_digest)
            }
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
    // formal: blocked — Read the held Sandbox, its issuance and any requested credential on the given session. | Awaited MongoDB driver | rollback_reads_mint admits the read, issued_row requires the row, after_revive_issuance selects the next step, and sealed_mint_custody decides whether the key may be returned. | revive_rollback_issuance_keeps_its_read_order_and_session
    pub(crate) async fn revive_issuance_for_rollback(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        generation: u64,
    ) -> Result<ReviveIssuanceDisposition, ApplyError> {
        use layer2_core::sandbox::store::SandboxStoreError;
        let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
        if !rollback_reads_mint(RolledBackRevive {
            kind: ctx.lease.op_kind,
            phase: ctx.lease.phase,
            sandboxes: (ctx.sandbox_id.as_str(), sandbox.id.as_str()),
            generations: (sandbox.credential.key_generation, generation),
            source: revive::issued_source(&sandbox.credential.source),
        }) {
            return Err(conflict());
        }
        let condition = revive::revive_credential_condition(sandbox, generation)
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
            .map_err(ApplyError::Driver)?;
        let parent = issued_row(parent, conflict())?;
        let row = self
            .intents
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let intent = row
            .map(decode)
            .transpose()
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        let counter = parent.get("credential_issuance_fence");
        let signed = counter.and_then(|value| match value {
            bson::Bson::Int32(value) => Some(i64::from(*value)),
            bson::Bson::Int64(value) => Some(*value),
            _ => None,
        });
        let key = ctx.keys().credential_issuance_key();
        let observed = intent.as_ref().map(|intent| StoredReviveMint {
            sandboxes: (intent.sandbox_id.as_str(), sandbox.id.as_str()),
            owners: (intent.owner.as_str(), sandbox.owner.as_str()),
            generations: (intent.generation, generation),
            operations: (&intent.operation_id, key.as_str()),
            fences: (intent.original_fence, ctx.lease.originating_fence()),
            request: match &intent.identity {
                IssuanceIdentity::Prepared {
                    provider_identity,
                    request_digest,
                } => Some((provider_identity, request_digest)),
                IssuanceIdentity::LegacyUnobserved => None,
            },
            accepted: matches!(intent.state, IssuanceState::Accepted),
        });
        match after_revive_issuance(observed, counter.is_some(), signed) {
            ReviveIssuanceAction::Conflict => Err(conflict()),
            ReviveIssuanceAction::NoDispatch => Ok(ReviveIssuanceDisposition::NoDispatch),
            ReviveIssuanceAction::Unknown {
                operation,
                provider_identity,
                request_digest,
            } => Ok(ReviveIssuanceDisposition::Unknown {
                mint_op_id: operation.to_owned(),
                provider_identity: provider_identity.clone(),
                request_digest: request_digest.clone(),
            }),
            ReviveIssuanceAction::ReadCredential { provider_identity } => {
                let material = self
                    .collection
                    .find_one(doc! { "_id": super::credential_id(&sandbox.id, generation) })
                    .session(session)
                    .await
                    .map_err(ApplyError::Driver)?;
                let material = issued_row(material, conflict())?;
                if !sealed_mint_custody(
                    (&material.sandbox_id, sandbox.id.as_str()),
                    (&material.owner, sandbox.owner.as_str()),
                    (material.generation, generation),
                    (
                        issued_source(&material.source),
                        issued_source(&sandbox.credential.source),
                    ),
                    crate::auth::keys::valid_provider_key_id(&material.provider_key_id),
                ) {
                    return Err(conflict());
                }
                Ok(ReviveIssuanceDisposition::Accepted {
                    provider_identity: provider_identity.clone(),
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
        struct ReserveBody<'a> {
            store: &'a MongoSandboxCredentialStore,
            sandbox: &'a Sandbox,
            authority: CredentialIssuanceFence<'a>,
            intent: &'a CredentialIssuance,
            replacement: Document,
            credentials: mongodb::Collection<Document>,
            database: mongodb::Database,
        }
        impl AdmittedIssuanceBody for ReserveBody<'_> {
            async fn execute(
                &mut self,
                session: &mut ClientSession,
            ) -> Result<bool, IssuanceWriteError> {
                let existing = self
                    .store
                    .intents
                    .find_one(doc! { "_id": self.sandbox.id.as_str() })
                    .session(&mut *session)
                    .await
                    .map_err(IssuanceWriteError::Driver)?;
                let filter = if let Some(existing) = existing {
                    let previous = decode(existing)?;
                    if previous.owner != self.sandbox.owner
                        || previous.generation > self.sandbox.credential.key_generation
                        || previous.generation >= self.intent.generation
                        || previous.operation_id == self.intent.operation_id
                    {
                        return Ok(false);
                    }
                    if previous.state == IssuanceState::Unknown {
                        let settled = crate::store::sandbox_transactions::settled_revive_mint(
                            &self.database,
                            session,
                            &previous,
                        )
                        .await
                        .map_err(|error| match error {
                            ApplyError::Driver(error) => IssuanceWriteError::Driver(error),
                            ApplyError::Domain(
                                layer2_core::sandbox::store::SandboxStoreError::Corrupt(message),
                            ) => IssuanceWriteError::Custody(CredentialCustodyError::Corrupt(
                                message,
                            )),
                            ApplyError::Domain(error) => {
                                IssuanceWriteError::Custody(unavailable(error))
                            }
                        })?;
                        if !settled {
                            return Ok(false);
                        }
                    }
                    doc! { "_id": self.sandbox.id.as_str(), "record.operation_id": previous.operation_id }
                } else {
                    let row = self
                        .store
                        .sandboxes
                        .find_one(doc! { "_id": self.sandbox.id.as_str() })
                        .projection(doc! { "credential_issuance_fence": 1 })
                        .session(&mut *session)
                        .await
                        .map_err(IssuanceWriteError::Driver)?
                        .ok_or_else(corrupt)?;
                    if !matches!(
                        row.get("credential_issuance_fence"),
                        None | Some(bson::Bson::Int64(0) | bson::Bson::Int32(0))
                    ) {
                        return Err(corrupt().into());
                    }
                    doc! { "_id": self.sandbox.id.as_str(), "record": { "$exists": false } }
                };
                crate::store::work_schema::floor::retain_rows(&self.credentials, session)
                    .await
                    .map_err(IssuanceWriteError::Driver)?;
                let result = self
                    .store
                    .intents
                    .replace_one(filter, self.replacement.clone())
                    .upsert(true)
                    .session(&mut *session)
                    .await
                    .map_err(IssuanceWriteError::Driver)?;
                if result.matched_count != 1 && result.upserted_id.is_none() {
                    return Ok(false);
                }
                match self.authority {
                    CredentialIssuanceFence::Create(ctx) => {
                        self.store
                            .reserve_create_guard(session, ctx, self.intent)
                            .await
                    }
                    _ => Ok(true),
                }
            }
        }
        let body = ReserveBody {
            store: self,
            sandbox,
            authority,
            intent,
            replacement: intent_document(intent)?,
            credentials: self.collection.clone_with_type::<Document>(),
            database: self.client.database(&self.sandboxes.namespace().db),
        };
        run_admitted_issuance(self, sandbox, authority, intent.generation, corrupt, body).await
    }

    async fn write_admitted_issuance(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        authority: CredentialIssuanceFence<'_>,
        generation: u64,
    ) -> Result<TransitionOutcome, IssuanceWriteError> {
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
                        revive::revive_credential_condition(sandbox, generation)?,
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
        let mutation = doc! { "$inc": { "credential_issuance_fence": 1_i64 } };
        match write_fence {
            Some(fence) => {
                transition_with_fence_where(
                    &self.sandboxes,
                    session,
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
                    session,
                    sandbox.id.as_str(),
                    None,
                    predicate,
                    mutation,
                )
                .await
            }
        }
        .map_err(Into::into)
    }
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

fn unavailable(error: impl std::fmt::Display) -> CredentialCustodyError {
    CredentialCustodyError::Unavailable(error.to_string())
}
