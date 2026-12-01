use super::*;
use crate::store::outbox_debts::{
    DebtResource, DebtWriter, DispatchReservation, GuardRef, Origin, OutboxDebtStore,
    PreparedMintIdentity, WriterError,
};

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

impl MongoSandboxCredentialStore {
    pub(super) async fn reserve_create_guard(
        &self,
        session: &mut ClientSession,
        ctx: &OperationContext,
        intent: &CredentialIssuance,
    ) -> Result<bool, CredentialCustodyError> {
        let IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } = &intent.identity
        else {
            return Err(corrupt());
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
            Err(error) => Err(unavailable(error)),
        }
    }
}
