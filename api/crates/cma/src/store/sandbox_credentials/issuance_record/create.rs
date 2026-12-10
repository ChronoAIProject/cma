use super::*;
use crate::sandbox::IssuanceObservation;
use crate::store::outbox_debts::{
    DebtResource, DebtWriter, DispatchReservation, GuardRef, Origin, OutboxDebtStore,
    PreparedMintIdentity, WriterError,
};
use layer2_core::sandbox::{store::SandboxStoreError, SandboxCredentialAuthority};

pub(super) fn is_create(
    sandbox: &Sandbox,
    ctx: &OperationContext,
    intent: &CredentialIssuance,
) -> bool {
    matches!(
        ctx.lease.op_kind,
        MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
    ) && ctx.lease.phase == OpExecPhase::Executing
        && ctx.sandbox_id == sandbox.id
        && intent.generation == 1
        && sandbox.credential.pending.is_none()
}

pub(super) fn create_credential_condition(
    sandbox: &Sandbox,
    ctx: &OperationContext,
) -> Result<Document, CredentialCustodyError> {
    let phase = crate::store::work_schema::sandbox_phase_filter(
        "provisioning",
        ctx,
        OpExecPhase::Executing,
        true,
    )
    .map_err(unavailable)?;
    let credential = bson::serialize_to_document(&sandbox.credential).map_err(unavailable)?;
    Ok(doc! { "$and": [
        phase,
        doc! {
            "owner": sandbox.owner.as_str(),
            "record.credential": credential,
            "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] },
        },
    ] })
}

fn matches_create_observation(
    sandbox: &Sandbox,
    ctx: &OperationContext,
    intent: &CredentialIssuance,
) -> bool {
    is_create(sandbox, ctx, intent)
        && intent.state == IssuanceState::Unknown
        && sandbox.credential.source.is_managed()
        && sandbox.credential.next_generation() == Some(intent.generation)
        && intent.sandbox_id == sandbox.id
        && intent.owner == sandbox.owner
        && intent.original_fence == ctx.lease.originating_fence()
        && intent.operation_id == ctx.keys().credential_issuance_key().as_str()
        && matches!(intent.identity, IssuanceIdentity::Prepared { .. })
}

impl MongoSandboxCredentialStore {
    pub(crate) async fn confirm_create_observation(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        intent: &CredentialIssuance,
    ) -> Result<bool, CredentialCustodyError> {
        if !matches_create_observation(sandbox, ctx, intent) {
            return Ok(false);
        }
        Ok(self
            .sandboxes
            .find_one(create_credential_condition(sandbox, ctx)?)
            .projection(doc! { "_id": 1 })
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .is_some())
    }

    pub(crate) async fn record_create_observation(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        intent: &CredentialIssuance,
        observation: IssuanceObservation,
    ) -> Result<(), CredentialCustodyError> {
        if !matches_create_observation(sandbox, ctx, intent) {
            return Err(corrupt());
        }
        let observation = match observation {
            IssuanceObservation::MetadataOnly { matches } => {
                doc! { "kind": "metadata_only", "matches": i64::try_from(matches).map_err(unavailable)? }
            }
            IssuanceObservation::Unavailable => doc! { "kind": "unavailable" },
        };
        let expected = bson::serialize_to_document(intent).map_err(unavailable)?;
        let due = bson::DateTime::parse_rfc3339_str(&intent.next_check_at).map_err(unavailable)?;
        let guard = doc! {
            "_id": intent.sandbox_id.as_str(),
            "document_schema_version": 1_i64,
            "$expr": { "$and": [
                { "$eq": ["$record", { "$literal": expected }] },
                { "$lte": [due, "$$NOW"] },
            ] },
        };
        struct ObservationBody<'a> {
            store: &'a MongoSandboxCredentialStore,
            guard: Document,
            observation: Document,
        }
        impl AdmittedIssuanceBody for ObservationBody<'_> {
            async fn execute(
                &mut self,
                session: &mut ClientSession,
            ) -> Result<bool, IssuanceWriteError> {
                let updated = self
                    .store
                    .intents
                    .update_one(
                        self.guard.clone(),
                        vec![doc! { "$set": {
                            "last_observation": { "$literal": &self.observation },
                            "observed_at": "$$NOW",
                            "record.next_check_at": { "$dateToString": {
                                "format": "%Y-%m-%dT%H:%M:%SZ", "timezone": "UTC",
                                "date": { "$dateAdd": { "startDate": "$$NOW", "unit": "second", "amount": 30_i64 } },
                            } },
                        } }],
                    )
                    .session(session)
                    .await
                    .map_err(IssuanceWriteError::Driver)?;
                if updated.matched_count != 1 {
                    return Err(unavailable("credential observation is no longer due").into());
                }
                Ok(true)
            }
        }
        run_admitted_issuance(
            self,
            sandbox,
            CredentialIssuanceFence::Create(ctx),
            intent.generation,
            || unavailable("credential observation authority was superseded"),
            ObservationBody {
                store: self,
                guard,
                observation,
            },
        )
        .await
        .map(|_| ())
    }

    /// Qualify the accepted mint before settling its D1 guard in Phase C.
    /// The caller owns the guarded parent write and transaction resolution.
    pub(crate) async fn accepted_create_mint_in_session(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        authority: &SandboxCredentialAuthority,
    ) -> Result<PreparedMintIdentity, ApplyError> {
        let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
        if !sandbox.credential.source.is_managed()
            || ctx.sandbox_id != sandbox.id
            || ctx.lease.phase != OpExecPhase::Executing
            || !matches!(
                ctx.lease.op_kind,
                MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
            )
            || authority.generation != 1
        {
            return Err(conflict());
        }
        let row = self
            .intents
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let intent = decode(row)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        if intent.owner != sandbox.owner
            || intent.sandbox_id != sandbox.id
            || intent.generation != authority.generation
            || intent.state != IssuanceState::Accepted
            || intent.operation_id != ctx.keys().credential_issuance_key().as_str()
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
        let row = self
            .collection
            .find_one(
                doc! { "_id": super::super::credential_id(&sandbox.id, authority.generation) },
            )
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let material = self
            .material(row)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        if material.sandbox_id != sandbox.id
            || material.owner != sandbox.owner
            || material.source != sandbox.credential.source
            || &material.authority != authority
            || !material.matches_connection(sandbox)
        {
            return Err(conflict());
        }
        Ok(PreparedMintIdentity {
            provider_identity,
            request_digest,
        })
    }

    pub(super) async fn reserve_create_guard(
        &self,
        session: &mut ClientSession,
        ctx: &OperationContext,
        intent: &CredentialIssuance,
    ) -> Result<bool, IssuanceWriteError> {
        let IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } = &intent.identity
        else {
            return Err(corrupt().into());
        };
        let origin = Origin {
            resource: DebtResource::Sandbox(ctx.sandbox_id.clone()),
            sandbox_id: ctx.sandbox_id.clone(),
            owner_id: intent.owner.clone(),
            op_id: ctx.lease.op_id.clone(),
            op_fence: ctx.lease.originating_fence(),
            write_fence: ctx.lease.op_fence,
        };
        let guard = GuardRef {
            debt_key: origin.debt_key(layer2_core::CompensationDebtKind::CredentialRevoke),
            mint_key: ctx.keys().credential_issuance_key(),
            origin,
        };
        let prepared = PreparedMintIdentity {
            provider_identity: provider_identity.clone(),
            request_digest: request_digest.clone(),
        };
        let database = self.client.database(&self.sandboxes.namespace().db);
        match OutboxDebtStore::new(&database)
            .record_mint_dispatch_intent(session, &guard, &prepared)
            .await
        {
            Ok(DispatchReservation::Reserved) => Ok(true),
            Ok(DispatchReservation::Existing)
            | Err(WriterError::StaleFence | WriterError::Superseded) => Ok(false),
            Err(WriterError::Mongo(error)) => Err(IssuanceWriteError::Driver(error)),
            Err(error) => Err(unavailable(error).into()),
        }
    }
}
