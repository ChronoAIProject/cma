use super::*;

pub(super) struct CapturedClaim {
    pub(super) work: ClaimedWork,
    operation: Option<tokio::sync::Mutex<OperationContext>>,
}

pub(super) async fn captured(store: &MongoSandboxStore, kind: Kind) -> CapturedClaim {
    match kind {
        Kind::Sandbox => {
            let context = kind.sandbox_operation(store).await.unwrap().unwrap();
            let row = store
                .get_sandbox(&context.sandbox_id)
                .await
                .unwrap()
                .unwrap();
            let lease = row.operation_lease().unwrap();
            assert_eq!(lease.op_id, context.lease.op_id);
            assert_eq!(lease.op_fence, context.lease.op_fence);
            assert_eq!(lease.owner_member, context.lease.owner_member);
            let mut context = context;
            context.lease = lease.clone();
            CapturedClaim {
                work: ClaimedWork::Sandbox(Box::new(row)),
                operation: Some(tokio::sync::Mutex::new(context)),
            }
        }
        Kind::Workspace => CapturedClaim {
            work: ClaimedWork::Workspace(Box::new(
                store
                    .get_workspace(&WorkspaceId(kind.id().into()))
                    .await
                    .unwrap()
                    .unwrap(),
            )),
            operation: None,
        },
    }
}

pub(super) async fn renew(
    store: &MongoSandboxStore,
    claim: &CapturedClaim,
) -> Result<Option<WorkLeaseGrant>, SandboxStoreError> {
    match &claim.work {
        ClaimedWork::Sandbox(_) => {
            let mut context = claim.operation.as_ref().unwrap().lock().await;
            let phases = store.sandbox_phases("provisioning");
            let now = phases.server_time_ms().await?;
            let renewed = match phases.renew_operation_lease(&context, now).await? {
                Confirmed::Applied(lease) | Confirmed::Replayed(lease) => lease,
                Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
            };
            assert_eq!(renewed.op_id, context.lease.op_id);
            assert_eq!(renewed.op_fence, context.lease.op_fence);
            assert_eq!(renewed.owner_member, context.lease.owner_member);
            assert_eq!(renewed.deadline_at_ms, context.lease.deadline_at_ms);
            let expiry = mongodb::bson::DateTime::from_millis(renewed.lease_until_ms);
            let grant = WorkLeaseGrant::new(
                layer2_core::rfc3339_at(expiry.to_system_time()),
                renewed.lease_until_ms - now,
            )?;
            context.lease = renewed;
            Ok(Some(grant))
        }
        ClaimedWork::Workspace(row) => store.renew_workspace_authority(row, &at(0), &at(15)).await,
    }
}

pub(super) async fn complete(
    store: &MongoSandboxStore,
    claim: &CapturedClaim,
) -> Result<(), SandboxStoreError> {
    match &claim.work {
        ClaimedWork::Sandbox(row) => {
            let context = claim.operation.as_ref().unwrap().lock().await;
            let mut next = row.as_ref().clone();
            next.name = "survivor-publication".into();
            let completed_at = at(0);
            next.work.settle(completed_at.clone());
            next.transition(SandboxStatus::Active, completed_at, None)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            let fields = crate::store::sandboxes::sandbox_replacement_fields(&next)?;
            match store
                .sandbox_phases("provisioning")
                .commit_success_phase(&context, doc! {"$set": fields})
                .await?
            {
                Confirmed::Applied(()) | Confirmed::Replayed(()) => Ok(()),
                Confirmed::StaleFence | Confirmed::Superseded => Err(SandboxStoreError::Conflict),
            }
        }
        ClaimedWork::Workspace(row) => {
            let mut next = row.as_ref().clone();
            next.name = "survivor-publication".into();
            let completed_at = at(0);
            next.work.reset_schedule(completed_at.clone());
            next.record_resolved_commit("b".repeat(40))
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            next.transition(WorkspaceStatus::Ready, completed_at, None)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            store.save_workspace(row.revision, next).await
        }
    }
}
