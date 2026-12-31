use crate::store::outbox_debts::DebtOriginExt as _;
use super::*;
use crate::store::outbox_debts::{DebtResource, GuardRef, Origin, WriterError};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use mongodb::bson::{Bson, Document};
use mongodb::ClientSession;

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

async fn require_clear_create_effects(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    row: &Document,
    current: &Sandbox,
) -> Result<(), ApplyError> {
    use layer2_core::CompensationDebtKind::CredentialRevoke;

    let Some(create) = current.operation_lease().filter(|lease| {
        matches!(
            lease.op_kind,
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
        )
    }) else {
        return Ok(());
    };
    let in_flight = current.in_flight_operation().is_some();
    // Once rollback fences Create, the shared seal can transfer only the
    // adopted allocation. Its inventory validates the original Claim, Home
    // and dispatch together before committing the release debt.
    let adopted_rollback = current.status == SandboxStatus::Provisioning
        && create.op_kind == MajorOpKind::ProvisionSandbox
        && create.phase == OpExecPhase::FencingRollback
        && row.contains_key(crate::store::warm_pools_v2::detached_home::DETACHED_AUTHORITY)
        && row
            .get_document("op_create_allocation_dispatch")
            .is_ok_and(|dispatch| {
                dispatch.get_str("op_id").ok() == Some(create.op_id.as_str())
                    && dispatch
                        .get_i64("origin_fence")
                        .ok()
                        .and_then(|n| u64::try_from(n).ok())
                        == Some(create.originating_fence())
            });
    if in_flight
        && !adopted_rollback
        && ["op_create_allocation_dispatch", "op_create_home_dispatch"]
            .iter()
            .any(|field| row.get(*field).is_some_and(|value| *value != Bson::Null))
    {
        return Err(conflict());
    }
    let origin = Origin {
        resource: DebtResource::Sandbox(current.id.clone()),
        sandbox_id: current.id.clone(),
        owner_id: current.owner.clone(),
        op_id: create.op_id.clone(),
        op_fence: create.originating_fence(),
        write_fence: create.op_fence,
    };
    let guard = GuardRef {
        debt_key: origin.debt_key(CredentialRevoke),
        mint_key: origin.key_tree().credential_issuance_key(),
        origin,
    };
    let dispatch_marker = row.get("mint_dispatch_guard_key");
    let stored = match store.outbox_debts().read_guard(session, &guard).await {
        Ok(stored) => stored,
        Err(WriterError::Missing)
            if dispatch_marker.is_none()
                && !(in_flight && current.credential.source.is_managed()) =>
        {
            return Ok(());
        }
        Err(WriterError::Mongo(error)) => return Err(ApplyError::Driver(error)),
        Err(_) => return Err(conflict()),
    };
    // Mint reservation writes both documents in the same transaction and
    // contends with the guarded parent write below.
    let prepared = stored.contains_key("prepared");
    let matching_dispatch = match dispatch_marker {
        None => !prepared,
        Some(Bson::String(key)) => prepared && key == &guard.debt_key,
        Some(_) => false,
    };
    match (matching_dispatch, stored.get_str("status").ok(), prepared) {
        (true, Some("guard_pending"), false) | (true, Some("settled"), _) => Ok(()),
        (true, Some("guard_pending"), true) if adopted_rollback => Ok(()),
        _ => Err(conflict()),
    }
}

impl MongoSandboxStore {
    // This read and the seal share a snapshot. Any concurrent change to the
    // predecessor forces the transaction to retry against this same request.
    pub(in crate::store) async fn check_operator_retirement(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
    ) -> Result<(), ApplyError> {
        let row = self
            .sandboxes
            .find_one(crate::store::work_schema::query(doc! {
                "_id": expected.id.as_str(),
                "owner": expected.owner.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            }))
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
        if current != *expected
            || current.lifecycle.runtime_provision.is_some()
            || row.contains_key("channel_reuse_cleanup_execution")
            || crate::store::native_retirement_action::action_from(&row)
                .map_err(ApplyError::Domain)?
                .is_some()
        {
            return Err(conflict());
        }
        require_clear_create_effects(self, session, &row, &current).await
    }
}

pub(super) async fn admit(
    store: &MongoSandboxStore,
    expected: &Sandbox,
    requested_at: &str,
) -> Result<Sandbox, SandboxStoreError> {
    store
        .retire_sandbox_by_id(
            &expected.owner,
            &expected.id,
            requested_at,
            false,
            Some(expected),
            |id, _| store.notify_sandbox_admitted(id),
        )
        .await
}
