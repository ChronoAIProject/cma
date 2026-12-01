use super::*;

pub(super) mod operation_completion;
mod operator_retirement;
pub(in crate::store) use operation_completion::settled_revive_mint;

pub(super) mod launch_grant_repair {
    use super::*;
    use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::{Sandbox, SandboxOrigin, SandboxStatus};
    use layer2_core::{sandbox_shard_id, DeterministicKeyTree};
    use mongodb::bson::{self, Bson, Document};

    fn conflict() -> SandboxStoreError {
        SandboxStoreError::Conflict
    }

    fn routed_member(
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
    ) -> Result<String, SandboxStoreError> {
        let bucket = sandbox_shard_id(sandbox.id.as_str());
        store
            .sandbox_admission_routing()
            .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
            .and_then(|view| {
                view.owner_of(bucket)
                    .map(|member| member.instance_id.clone())
            })
            .ok_or_else(|| {
                SandboxStoreError::Unavailable("Sandbox repair placement is unavailable".into())
            })
    }

    fn repair_operation_id(sandbox: &Sandbox, launch_id: &str) -> String {
        let client_key = match sandbox.operation_lease() {
            Some(lease) => format!(
                "{}:{launch_id}:{}:{}",
                launch_id.len(),
                lease.op_fence,
                lease.op_id,
            ),
            None => format!("{}:{launch_id}", launch_id.len()),
        };
        DeterministicKeyTree::ingress_scope_key(
            sandbox.owner.as_str(),
            "sandbox-launch-service-grant-repair",
            &client_key,
        )
    }

    pub(super) async fn propose(
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
        launch_id: &str,
    ) -> Result<ActiveOpLease, SandboxStoreError> {
        let now = store.sandbox_phases("failed").server_time_ms().await?;
        ActiveOpLease::successor(
            sandbox.operation_lease(),
            repair_operation_id(sandbox, launch_id),
            MajorOpKind::ProvisionSandbox,
            routed_member(store, sandbox)?,
            now,
        )
        .ok_or_else(conflict)
    }

    // Reapply the aggregate transition to the transaction's predecessor. The
    // proposed lease has no authority until this guarded write and event commit.
    pub(in crate::store::sandbox_transactions) fn guard(
        store: &MongoSandboxStore,
        row: &Document,
        current: &Sandbox,
        next: &Sandbox,
        event: (&str, &SandboxEventKind),
        fields: &mut Document,
        predicate: Document,
    ) -> Result<Option<Document>, SandboxStoreError> {
        if current.status != SandboxStatus::Failed || next.status != SandboxStatus::Provisioning {
            return Ok(None);
        }
        let SandboxOrigin::Trigger { launch_id } = &current.origin else {
            return Ok(None);
        };
        let lease = next.operation_lease().ok_or_else(conflict)?;
        if !matches!(
            event.1,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Failed,
                to: SandboxStatus::Provisioning
            }
        ) || lease.owner_member != routed_member(store, current)?
            || lease.op_id != repair_operation_id(current, launch_id)
        {
            return Err(conflict());
        }
        let mut expected = current.clone();
        expected
            .repair_service_grant_failure(launch_id, event.0.to_owned(), lease.clone())
            .map_err(|_| conflict())?;
        if &expected != next {
            return Err(conflict());
        }
        let epoch = super::super::readback::launch_repair_epoch(
            row.get("owner_epoch"),
            current.operation_lease().is_some(),
        )?;
        let generation = signed(
            current.lifecycle.runtime_generation_high_water,
            "runtime_generation",
        )
        .map_err(SandboxStoreError::Corrupt)?;
        let target = super::super::readback::launch_repair_target(row, current)?;
        let serialize = |error: bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
        fields.insert(
            "op_lease",
            bson::serialize_to_document(lease).map_err(serialize)?,
        );
        fields.insert("shard_id", i32::from(sandbox_shard_id(next.id.as_str())));
        fields.insert("owner_epoch", epoch);
        fields.insert("runtime_generation", generation);
        fields.insert(
            "op_quiescence_target",
            bson::serialize_to_document(&target).map_err(serialize)?,
        );
        fields.insert("op_attempt", 0_i64);
        let predecessor = current.operation_lease().map(|lease| lease.op_fence);
        let admission_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
            .expect("the fixed lease duration fits in i64");
        let filter = lifecycle_admission_filter(
            next.id.as_str(),
            predecessor,
            "failed",
            doc! { "$and": [
                predicate,
                doc! {
                    "op_lease": row.get("op_lease").cloned().unwrap_or(Bson::Null),
                    "owner_epoch": row.get("owner_epoch").cloned().unwrap_or(Bson::Null),
                    "$expr": { "$and": [
                        { "$lt": [{ "$toLong": "$$NOW" }, lease.lease_until_ms] },
                        { "$lte": [lease.lease_until_ms, { "$add": [{ "$toLong": "$$NOW" }, admission_ms] }] },
                    ] },
                },
            ] },
        )
        .map_err(super::super::sandbox_save::operation_phase::guarded_error)?;
        Ok(Some(filter))
    }
}

mod operation_claims {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
    use crate::store::transaction_terminal::GuardedTerminal;
    use cma_am_mongo_primitives::guarded::{
        check_fence, preempt_with_fence, FenceCheck, PreemptionOutcome,
    };
    use mongodb::bson;

    use super::super::sandbox_save::operation_phase::{
        guarded_error, unavailable, MongoSandboxPhases,
    };

    impl MongoSandboxPhases<'_> {
        pub(crate) async fn server_time_ms(&self) -> Result<i64, SandboxStoreError> {
            Ok(self
                .store
                .client
                .database("admin")
                .run_command(doc! { "hello": 1 })
                .await
                .map_err(unavailable)?
                .get_datetime("localTime")
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                .timestamp_millis())
        }

        /// Reclaim an expired operation after the acquire path confirms
        /// membership, placement and the receiver epoch.
        pub(crate) async fn claim_expired_operation(
            &self,
            ctx: &OperationContext,
            member: &str,
            epoch: u64,
        ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
            let incumbent = member == ctx.lease.owner_member;
            if member.is_empty()
                || (incumbent && epoch != ctx.owner_epoch)
                || (!incumbent && epoch <= ctx.owner_epoch)
            {
                return Err(SandboxStoreError::InvalidTransaction(
                    "expired operation claim has invalid custody",
                ));
            }
            let now = self.server_time_ms().await?;
            let mut session = self
                .store
                .client
                .start_session()
                .await
                .map_err(unavailable)?;
            start_transaction(&mut session).await.map_err(unavailable)?;
            let successor = match self
                .claim_expired_in_session(ctx, member, epoch, now, &mut session)
                .await
            {
                Ok(Confirmed::Applied(successor)) => successor,
                result => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return result;
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(successor)),
                CommitOutcome::Unknown(error) => {
                    let filter = self.filters(&successor, successor.lease.phase, true)?;
                    self.store
                        .read_sandbox_operation_commit(&session, filter, error)
                        .await?;
                    Ok(Confirmed::Replayed(successor))
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            }
        }

        async fn claim_expired_in_session(
            &self,
            previous: &OperationContext,
            member: &str,
            epoch: u64,
            now: i64,
            session: &mut mongodb::ClientSession,
        ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
            let collection = &self.store.sandboxes;
            match check_fence(
                collection,
                session,
                previous.resource_id(),
                previous.lease.op_fence,
            )
            .await
            .map_err(guarded_error)?
            {
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
                FenceCheck::Current => {}
            }
            let mut filter = self.filters(previous, previous.lease.phase, false)?;
            filter.insert(
                "op_lease.lease_until_ms",
                doc! {
                    "$eq": previous.lease.lease_until_ms, "$lte": now
                },
            );
            filter.insert(
                "$or",
                vec![
                    doc! { "op_retry_at_ms": null },
                    doc! { "op_retry_at_ms": { "$lte": now } },
                ],
            );
            if collection
                .find_one(filter)
                .session(&mut *session)
                .await
                .map_err(unavailable)?
                .is_none()
            {
                return Ok(Confirmed::Superseded);
            }
            let mut successor = previous.clone();
            successor.lease = if member == previous.lease.owner_member {
                previous.lease.reacquire_expired(now)
            } else {
                previous.lease.take_over(member.to_owned(), now)
            }
            .ok_or(SandboxStoreError::InvalidTransaction(
                "expired operation lease cannot advance",
            ))?;
            successor.owner_epoch = epoch;
            let lease = bson::serialize_to_document(&successor.lease)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            match preempt_with_fence(
                collection,
                session,
                previous.resource_id(),
                lease,
                doc! { "$set": {
                    "owner_epoch": signed(successor.owner_epoch, "owner_epoch")
                        .map_err(SandboxStoreError::Corrupt)?,
                } },
            )
            .await
            .map_err(guarded_error)?
            {
                PreemptionOutcome::Applied { fence } if fence == successor.lease.op_fence => {
                    Ok(Confirmed::Applied(successor))
                }
                PreemptionOutcome::Applied { .. } => Err(SandboxStoreError::Conflict),
                PreemptionOutcome::StaleFence => Ok(Confirmed::StaleFence),
                PreemptionOutcome::Superseded => Ok(Confirmed::Superseded),
            }
        }
    }
}
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::store::{SandboxTransactionError, SandboxTransactionOutcome};

#[async_trait::async_trait]
impl SandboxTransactionStore for MongoSandboxStore {
    async fn commit_sandbox_lifecycle_command(
        &self,
        current: &layer2_core::sandbox::Sandbox,
        command: &layer2_core::sandbox::store::SandboxLifecycleCommand,
    ) -> Result<layer2_core::sandbox::store::SandboxLifecycleCommandResult, SandboxStoreError> {
        self.commit_retained_lifecycle_command(current, command)
            .await
    }

    async fn admit_operator_retirement(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        requested_at: &str,
    ) -> Result<layer2_core::sandbox::Sandbox, SandboxStoreError> {
        operator_retirement::admit(self, sandbox, requested_at).await
    }

    async fn launch_grant_repair_lease(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        launch_id: &str,
        _requested_at: &str,
    ) -> Result<layer2_core::sandbox::lifecycle::ActiveOpLease, SandboxStoreError> {
        launch_grant_repair::propose(self, sandbox, launch_id).await
    }

    async fn retire_owned_sandbox(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        requested_at: &str,
    ) -> Result<layer2_core::sandbox::Sandbox, SandboxStoreError> {
        self.retire_owner_sandbox(sandbox, requested_at, |_, _| {
            self.sandbox_admitted.notify_one();
        })
        .await
    }

    async fn commit(&self, transaction: SandboxTransaction) -> Result<(), SandboxStoreError> {
        Ok(self.commit_with_outcome(transaction).await.map(|_| ())?)
    }

    async fn commit_with_outcome(
        &self,
        transaction: SandboxTransaction,
    ) -> Result<SandboxTransactionOutcome, SandboxTransactionError> {
        let wake = matches!(
            &transaction,
            SandboxTransaction::SaveSandboxAndAppend { sandbox, .. }
                if sandbox.in_flight_operation().is_some()
        ) || matches!(
            &transaction,
            SandboxTransaction::SaveWorkspaceAndAppend {
                repository_runtime: Some(_),
                ..
            }
        );
        let parent_ready = match &transaction {
            SandboxTransaction::SaveSandboxAndAppend { sandbox, event, .. } => {
                sandbox.status == layer2_core::sandbox::SandboxStatus::Active
                    && sandbox.credential.delivered
                    && matches!(event, SandboxEventKind::StatusChanged { from, to }
                        if *from != layer2_core::sandbox::SandboxStatus::Active
                            && *to == layer2_core::sandbox::SandboxStatus::Active)
            }
            SandboxTransaction::SaveWorkspaceAndAppend {
                workspace, event, ..
            } => {
                workspace.status == WorkspaceStatus::Ready
                    && matches!(event, SandboxEventKind::WorkspaceReady { .. })
            }
            _ => false,
        };
        let retirement = self.commit_aggregate_transaction(transaction).await?;
        // The successful return includes positively reconciled ambiguous commits.
        // A hint grants no authority; discovery and claims still use durable state.
        if wake || retirement.is_some() {
            self.sandbox_admitted.notify_one();
        }
        if parent_ready {
            self.agent_admitted.notify_one();
            self.agent_parent_ready.notify_waiters();
            self.access_admitted.notify_one();
        }
        Ok(SandboxTransactionOutcome::Applied)
    }
}

impl MongoSandboxStore {
    async fn commit_aggregate_transaction(
        &self,
        transaction: SandboxTransaction,
    ) -> Result<Option<RetirementReceipt>, SandboxTransactionError> {
        validate_transaction(&transaction)?;
        let mut last_transient = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let mut session = match self.client.start_session().await {
                Ok(session) => session,
                Err(error) if is_transient(&error) => {
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(error) => return Err(SandboxStoreError::Unavailable(error.to_string()).into()),
            };
            if let Err(error) = start_transaction(&mut session).await {
                if is_transient(&error) {
                    last_transient = Some(error.to_string());
                    continue;
                }
                return Err(SandboxStoreError::Unavailable(error.to_string()).into());
            }
            let receipt = match apply_transaction(self, &mut session, &transaction).await {
                Ok(receipt) => receipt,
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error.into());
                }
                Err(ApplyError::Driver(error))
                    if crate::store::native_retirement_action::retryable_body_error(&error) =>
                {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()).into());
                }
            };
            if let Err(error) = command_revival::require_current(&transaction) {
                let _ = session.abort_guarded().await;
                return Err(error.into());
            }
            let mut retirement = match &receipt {
                Receipt::SaveWorkspace(_, Some(RetirementOutcome::Sealed(receipt))) => {
                    Some(receipt.clone())
                }
                _ => None,
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(retirement),
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    let snapshot_time = session.operation_time().ok_or_else(|| {
                        SandboxTransactionError::Unresolved(format!(
                            "sandbox transaction commit remained unknown without an operation time: {error}"
                        ))
                    })?;
                    let commit_error = error.to_string();
                    let unresolved = commit_error.clone();
                    let store = self.clone();
                    return wait_for_reconciliation("sandbox transaction", async move {
                        if reconcile(
                            &store,
                            &transaction,
                            &receipt,
                            snapshot_time,
                            &mut retirement,
                        )
                        .await
                        .map_err(|error| SandboxTransactionError::Unresolved(error.to_string()))?
                        {
                            Ok(retirement)
                        } else {
                            Err(SandboxTransactionError::Unresolved(format!(
                                "sandbox transaction commit remained unknown: {unresolved}"
                            )))
                        }
                    })
                    .await
                    .map_err(|deadline| {
                        SandboxTransactionError::Unresolved(format!(
                            "{deadline}; ambiguous commit: {commit_error}"
                        ))
                    })?;
                }
                CommitOutcome::Failed(error) => {
                    return Err(SandboxTransactionError::Unresolved(error.to_string()));
                }
            }
        }
        Err(SandboxTransactionError::Aborted(format!(
            "sandbox transaction exhausted its retry budget: {}",
            last_transient.unwrap_or_else(|| "no driver result".into())
        )))
    }
}
