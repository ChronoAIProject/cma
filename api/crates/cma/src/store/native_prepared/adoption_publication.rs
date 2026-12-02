//! Commits receipt-qualified parent and child readiness together.
use super::unavailable;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::native_create::{ColdCreateReceipt, PreparedCreateReceipt};
use crate::store::sandbox_admission::atomic_create::{
    create_publication_at, settle_create_guard, settle_create_work, CREATE_PUBLICATION_AT,
};
use crate::store::sandbox_mongo::{
    commit_transaction, confirm_precommit_abort, is_transaction_write_conflict,
    start_transaction_with_phase, transient_retry_delay, CommitOutcome, MongoSandboxStore,
    WorkFenceAbort,
};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::MongoSandboxCredentialStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialAuthority, SandboxEventKind, SandboxStatus, SandboxStoreError,
    Workspace,
};
use mongodb::bson::doc;

#[path = "adoption_children.rs"]
mod children;
#[path = "adoption_settlement.rs"]
mod settlement;

impl MongoSandboxStore {
    pub(crate) async fn commit_cold_create(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        receipt: ColdCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || receipt.bootstrap.authority_fence != ctx.lease.op_fence
            || receipt.bootstrap.receipt.rt_op_id
                != ctx.keys().supervisor_operation_key("bootstrap").as_str()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let committed_at = create_publication_at(self, ctx, at).await?;
        let at = committed_at.as_str();
        let workspace = receipt.ready_workspace(at)?;
        self.commit_create_success(
            ctx,
            custody,
            &receipt.parent,
            &receipt.credential,
            CreateSuccessLineage::Cold(&workspace, &receipt.bootstrap),
            at,
        )
        .await
    }

    pub(crate) async fn commit_prepared_create(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        receipt: PreparedCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ClaimPreparedSandbox
            || receipt.resources.authority_fence != ctx.lease.op_fence
            || receipt.resources.receipt.rt_op_id
                != ctx
                    .keys()
                    .supervisor_operation_key("prepare_agent_resources")
                    .as_str()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let committed_at = create_publication_at(self, ctx, at).await?;
        self.commit_create_success(
            ctx,
            custody,
            &receipt.parent,
            &receipt.credential,
            CreateSuccessLineage::Prepared(&receipt),
            &committed_at,
        )
        .await
    }

    async fn commit_create_success(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        parent: &Sandbox,
        credential: &SandboxCredentialAuthority,
        lineage: CreateSuccessLineage<'_>,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ctx.sandbox_id != parent.id
            || ctx.lease.phase != OpExecPhase::Executing
            || parent.status != SandboxStatus::Provisioning
            || credential.generation != 1
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut active = parent.clone();
        active.credential.current = Some(credential.clone());
        active.credential.delivered = true;
        active.credential.key_generation = 1;
        settle_create_work(&mut active, at);
        // The numbered create's terminal write publishes a single successor.
        active.status = SandboxStatus::Active;
        active.revision = active
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        active.updated_at = at.to_owned();
        active.failure = None;
        active
            .validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&active)?;
        fields.insert(CREATE_PUBLICATION_AT, at);
        let phases = self.sandbox_phases("provisioning");
        let write = phases.prepare_phase_c(ctx, doc! {"$set": fields}, lineage.receipt()?)?;
        const MAX_ATTEMPTS: usize = 3;
        for attempt in 1..=MAX_ATTEMPTS {
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            if let Err(failure) =
                start_transaction_with_phase(&mut session, WorkFenceAbort::ConfirmWriteConflict)
                    .await
            {
                if failure.confirmed_fence_abort
                    && retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await
                {
                    continue;
                }
                return Err(unavailable(failure.error));
            }
            let result = async {
                let stored = self
                    .sandboxes
                    .find_one(doc! {"_id": parent.id.as_str()})
                    .session(&mut session)
                    .await
                    .map_err(ApplyError::Driver)?;
                let result = phases
                    .publish_terminal_in_session(&write, &mut session)
                    .await?;
                if result != Confirmed::Applied(()) {
                    return Ok(result);
                }
                let stored = stored.ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
                let current =
                    crate::store::sandboxes::read_sandbox(&stored).map_err(ApplyError::Domain)?;
                let mut snapshot = current.clone();
                snapshot.hydrate_operation_lease(parent.operation_lease().cloned());
                if &snapshot != parent {
                    return Err(ApplyError::Domain(SandboxStoreError::Conflict));
                }
                let mut events = match lineage {
                    CreateSuccessLineage::Cold(workspace, _) => {
                        let mut events = self
                            .publish_cold_workspace(&mut session, &stored, workspace)
                            .await?;
                        events.extend(
                            super::super::admission::publish_additional_workspaces(
                                self,
                                &mut session,
                                &stored,
                                parent,
                                ctx,
                                at,
                            )
                            .await?,
                        );
                        events
                    }
                    CreateSuccessLineage::Prepared(receipt) => {
                        self.publish_prepared_children(&mut session, ctx, receipt, at)
                            .await?
                    }
                };
                settle_create_guard(self, &mut session, custody, parent, ctx, credential).await?;
                crate::store::fresh_machine_origin::activate(
                    self,
                    &snapshot,
                    &active,
                    &ctx.lease,
                    &mut session,
                )
                .await?;
                events.push(SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Provisioning,
                    to: SandboxStatus::Active,
                });
                for kind in events {
                    let event = crate::store::sandbox_events::append_in_transaction(
                        self,
                        &mut session,
                        &parent.id,
                        at.to_owned(),
                        kind,
                    )
                    .await?;
                    crate::store::sandbox_usage::lifecycle_event(
                        self,
                        &mut session,
                        &event,
                        Some(parent.revision),
                    )
                    .await?;
                }
                Ok(result)
            }
            .await;
            match result {
                Ok(Confirmed::Applied(())) => {}
                Err(ApplyError::Driver(error)) if is_transaction_write_conflict(&error) => {
                    if confirm_precommit_abort(&mut session).await
                        && retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await
                    {
                        continue;
                    }
                    return Err(unavailable(error));
                }
                other => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return other.map_err(|err| match err {
                        ApplyError::Domain(error) => error,
                        ApplyError::Driver(error) => unavailable(error),
                    });
                }
            }
            let result = match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Confirmed::Applied(()),
                CommitOutcome::Unknown(error) => {
                    phases
                        .confirm_terminal_commit(&session, &write, error)
                        .await?
                }
                CommitOutcome::Retry(error) if is_transaction_write_conflict(&error) => {
                    if retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await {
                        continue;
                    }
                    return Err(unavailable(error));
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    return Err(unavailable(error))
                }
            };
            if matches!(result, Confirmed::Applied(()) | Confirmed::Replayed(())) {
                self.sandbox_admitted.notify_one();
                if matches!(lineage, CreateSuccessLineage::Prepared(_)) {
                    self.agent_admitted.notify_one();
                    self.notify_agent_command_admitted();
                }
            }
            return Ok(result);
        }
        unreachable!("the last publication attempt returns its result")
    }
}

async fn retry_create_publication(ctx: &OperationContext, attempt: usize, max: usize) -> bool {
    if attempt >= max {
        return false;
    }
    let delay = transient_retry_delay(attempt);
    let deadline = ctx.lease.deadline_at_ms.min(ctx.lease.lease_until_ms);
    let now = || mongodb::bson::DateTime::now().timestamp_millis();
    if now().saturating_add(delay.as_millis() as i64) >= deadline {
        return false;
    }
    tokio::time::sleep(delay).await;
    if now() >= deadline {
        return false;
    }
    tracing::debug!(
        op_kind = ?ctx.lease.op_kind,
        op_fence = ctx.lease.op_fence,
        attempt,
        "Retrying Create Phase C after a confirmed write conflict"
    );
    true
}

enum CreateSuccessLineage<'a> {
    Cold(
        &'a Workspace,
        &'a layer3_adapter::wire::v4::BootstrapRuntimeResponse,
    ),
    Prepared(&'a PreparedCreateReceipt),
}

impl CreateSuccessLineage<'_> {
    fn receipt(&self) -> Result<mongodb::bson::Document, SandboxStoreError> {
        #[derive(serde::Serialize)]
        struct ColdResult<'a> {
            workspace: &'a Workspace,
            bootstrap: &'a layer3_adapter::wire::v4::BootstrapRuntimeResponse,
        }

        match self {
            Self::Cold(workspace, bootstrap) => mongodb::bson::serialize_to_document(&ColdResult {
                workspace,
                bootstrap,
            }),
            Self::Prepared(receipt) => mongodb::bson::serialize_to_document(&receipt.resources),
        }
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }
}
