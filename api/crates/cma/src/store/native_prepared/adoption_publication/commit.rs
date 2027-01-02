//! Commit Create Phase C with the retained operation and receipt.
use super::publication_session::{PublicationSession, Reservation};
use super::{unavailable, CreateSuccessLineage};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::agent_log_segments::transaction_scope::CreateScope;
use crate::store::agent_log_segments::transaction_scope::{
    create_publication::CreatePublicationBody, TransactionScope,
};
use crate::store::sandbox_admission::atomic_create::{
    settle_create_guard, settle_create_work, CREATE_PUBLICATION_AT,
};
use crate::store::sandbox_mongo::{
    commit_transaction, confirm_precommit_abort, is_transaction_write_conflict,
    transient_retry_delay, CommitOutcome, MongoSandboxStore,
};
use crate::store::sandbox_transactions::{ApplyError, MongoSandboxPhases, SandboxTerminalWrite};
use crate::store::MongoSandboxCredentialStore;
use cma_operation_runner::fenced_timeout::create_publication_completion_rules::{
    create_publication_completion, CreateCommitAction, CreateCommitObservation,
    CreatePublicationNotice,
};
use cma_operation_runner::fenced_timeout::create_publication_parent_rules::{
    create_publication_parent, CreatePublicationParent, CreatePublicationParentStep,
};
use cma_operation_runner::fenced_timeout::create_publication_precommit_rules::{
    create_publication_precommit, CreatePrecommitAction, CreatePrecommitObservation,
    CreateStagingRefusal,
};
use cma_operation_runner::fenced_timeout::create_terminal_store_rules::{
    create_forward_revision, create_publication_retry, CreatePublicationGuardStep,
    CreateRetryObservation, CreateRetryStep,
};
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialAuthority, SandboxEventKind, SandboxStatus, SandboxStoreError,
};
use mongodb::bson::doc;
use mongodb::ClientSession;

impl MongoSandboxStore {
    pub(super) async fn commit_create_success(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        parent: &Sandbox,
        credential: &SandboxCredentialAuthority,
        lineage: CreateSuccessLineage<'_>,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let revision = create_forward_revision(
            ctx.sandbox_id.as_str(),
            parent.id.as_str(),
            ctx.lease.phase,
            parent.status,
            credential.generation,
            parent.revision,
        )
        .ok_or(SandboxStoreError::Conflict)?;
        let mut active = parent.clone();
        active.credential.current = Some(credential.clone());
        active.credential.delivered = true;
        active.credential.key_generation = 1;
        settle_create_work(&mut active, at);
        // The numbered create's terminal write publishes a single successor.
        active.status = SandboxStatus::Active;
        active.revision = revision;
        active.updated_at = at.to_owned();
        active.failure = None;
        active
            .validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&active)?;
        fields.insert(CREATE_PUBLICATION_AT, at);
        let phases = self.sandbox_phases("provisioning");
        let write = phases.prepare_phase_c(ctx, doc! {"$set": fields}, lineage.receipt()?)?;
        let pinned = lineage.pinned();
        const MAX_ATTEMPTS: usize = 3;
        for attempt in 1..=MAX_ATTEMPTS {
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            // No transaction starts while an earlier attempt may hold the
            // parent, and none at all once the operation's custody is gone.
            let recorded = match self
                .reserve_publication(ctx, &mut session, write.replay())
                .await?
            {
                Reservation::Reserved(recorded) => recorded,
                Reservation::Settled(settled) => return Ok(settled),
            };
            let body = CreatePublication {
                store: self,
                ctx,
                custody,
                parent,
                credential,
                lineage: &lineage,
                phases: &phases,
                write: &write,
                active: &active,
                reservation: &recorded,
                at,
            };
            self.confirm_reservation(ctx, &recorded, &mut session)
                .await?;
            let mut scope = match TransactionScope::start_create_publication(&mut session).await {
                Ok(scope) => scope,
                Err(failure) => {
                    let observed = CreatePrecommitObservation::StartFailed {
                        error: failure.error,
                        aborted: failure.confirmed_fence_abort,
                    };
                    match create_publication_precommit(observed) {
                        CreatePrecommitAction::ClearAndConsiderRetry(error) => {
                            self.clear_publication_session(ctx, &recorded).await;
                            if retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await {
                                continue;
                            }
                            return Err(unavailable(error));
                        }
                        CreatePrecommitAction::ReturnError(error) => {
                            return Err(unavailable(error))
                        }
                        _ => unreachable!("a failed transaction start always returns its error"),
                    }
                }
            };
            let staged = scope.publish_create_success(self, &body, pinned).await;
            let session = scope.release();
            let staged = match staged {
                Ok(Ok(result)) => Ok(result),
                Ok(Err(refusal)) => Err(CreateStagingRefusal::Roster(ApplyError::Domain(refusal))),
                Err(ApplyError::Driver(error)) if is_transaction_write_conflict(&error) => Err(
                    CreateStagingRefusal::WriteConflict(ApplyError::Driver(error)),
                ),
                Err(error) => Err(CreateStagingRefusal::OtherError(error)),
            };
            let action = create_publication_precommit(CreatePrecommitObservation::Staged(staged));
            let action = match action {
                CreatePrecommitAction::Abort(refusal) => {
                    let confirmed = confirm_precommit_abort(session).await;
                    create_publication_precommit(CreatePrecommitObservation::Aborted {
                        refusal,
                        confirmed,
                    })
                }
                action => action,
            };
            match action {
                CreatePrecommitAction::Commit => {}
                CreatePrecommitAction::ClearAndConsiderRetry(error) => {
                    self.clear_publication_session(ctx, &recorded).await;
                    if retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await {
                        continue;
                    }
                    return Err(create_apply_error(error));
                }
                CreatePrecommitAction::ReturnError(error) => return Err(create_apply_error(error)),
                CreatePrecommitAction::UnconfirmedRosterAbort => {
                    return Err(SandboxStoreError::Unavailable(
                        "Create publication abort is unconfirmed after a roster refusal".into(),
                    ));
                }
                CreatePrecommitAction::UnconfirmedAbort => {
                    return Err(SandboxStoreError::Unavailable(
                        "Create publication abort is unconfirmed".into(),
                    ));
                }
                CreatePrecommitAction::ClearAndReportRoster(refusal) => {
                    self.clear_publication_session(ctx, &recorded).await;
                    let refusal = create_apply_error(refusal);
                    tracing::warn!(
                        sandbox_id = %parent.id,
                        error = %refusal,
                        "Create publication refused its pinned Agents"
                    );
                    return Err(refusal);
                }
                CreatePrecommitAction::ClearAndReturn(result) => {
                    self.clear_publication_session(ctx, &recorded).await;
                    return result.map_err(create_apply_error);
                }
                CreatePrecommitAction::Abort(_) => {
                    unreachable!("an observed abort cannot request another abort")
                }
            }
            let observed = match commit_transaction(session).await {
                CommitOutcome::Committed => CreateCommitObservation::Committed,
                CommitOutcome::Unknown(error) => CreateCommitObservation::Unknown(error),
                CommitOutcome::Retry(error) => CreateCommitObservation::Retry {
                    write_conflict: is_transaction_write_conflict(&error),
                    error,
                },
                CommitOutcome::Failed(error) => CreateCommitObservation::Failed(error),
            };
            let prepared = matches!(lineage, CreateSuccessLineage::Prepared(_));
            let action = create_publication_completion(observed, prepared, pinned.len());
            let action = match action {
                CreateCommitAction::ReadTerminal(error) => {
                    let result = phases
                        .confirm_terminal_commit(session, &write, error)
                        .await?;
                    create_publication_completion(
                        CreateCommitObservation::Readback(result),
                        prepared,
                        pinned.len(),
                    )
                }
                action => action,
            };
            match action {
                CreateCommitAction::ClearAndConsiderRetry(error) => {
                    self.clear_publication_session(ctx, &recorded).await;
                    if retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await {
                        continue;
                    }
                    return Err(unavailable(error));
                }
                CreateCommitAction::ReturnError(error) => return Err(unavailable(error)),
                CreateCommitAction::ClearAndFinish { result, notice } => {
                    self.clear_publication_session(ctx, &recorded).await;
                    self.notify_create_publication(parent, notice);
                    return Ok(result);
                }
                CreateCommitAction::ReadTerminal(_) => {
                    unreachable!("an authoritative readback cannot request another read")
                }
            }
        }
        unreachable!("the last publication attempt returns its result")
    }

    // formal: blocked — Deliver the selected publication notifications in order. | Tokio notification and relay | fenced_timeout::create_publication_completion_rules::create_publication_completion | confirmed_create_clears_the_reservation_before_notifying
    fn notify_create_publication(&self, parent: &Sandbox, notice: CreatePublicationNotice) {
        match notice {
            CreatePublicationNotice::None => {}
            CreatePublicationNotice::Sandbox => self.notify_sandbox_admitted(&parent.id),
            CreatePublicationNotice::SandboxAndAgents => {
                self.notify_sandbox_admitted(&parent.id);
                self.agent_parent_ready.notify_waiters();
                self.notify_agent_admitted(&parent.id);
            }
            CreatePublicationNotice::SandboxAgentsAndCommands => {
                self.notify_sandbox_admitted(&parent.id);
                self.agent_parent_ready.notify_waiters();
                self.notify_agent_admitted(&parent.id);
                self.notify_agent_command_admitted_for_sandbox(&parent.id);
            }
        }
    }

    pub(crate) fn notify_prepared_agent_command_ready(&self, sandbox_id: &layer2_core::SandboxId) {
        self.notify_agent_command_admitted_for_sandbox(sandbox_id);
    }
}

fn create_apply_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => unavailable(error),
    }
}

/// Create Phase C's parent and Workspace writes, shared by every attempt.
struct CreatePublication<'a> {
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    custody: &'a MongoSandboxCredentialStore,
    parent: &'a Sandbox,
    credential: &'a SandboxCredentialAuthority,
    lineage: &'a CreateSuccessLineage<'a>,
    phases: &'a MongoSandboxPhases<'a>,
    write: &'a SandboxTerminalWrite,
    active: &'a Sandbox,
    reservation: &'a PublicationSession,
    at: &'a str,
}

impl CreatePublicationBody for CreatePublication<'_> {
    // formal: blocked — Stage the terminal write, then authorize companions against the exact parent snapshot. | MongoDB transaction and BSON decode | fenced_timeout::create_publication_parent_rules::create_publication_parent and fenced_timeout::create_terminal_store_rules::create_publication_guard | store::native_prepared::adoption::publication::publication_session::tests::a_changed_create_parent_refuses_all_companion_writes
    async fn stage(&self, session: &mut ClientSession) -> Result<Confirmed<()>, ApplyError> {
        let Self {
            store,
            ctx,
            custody,
            parent,
            credential,
            lineage,
            phases,
            write,
            active,
            reservation,
            at,
        } = *self;
        let stored = store
            .sandboxes
            .find_one(doc! {"_id": parent.id.as_str()})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        // The definitive transaction-start boundary: only the exact
        // reserving attempt proceeds. A replacement after this snapshot
        // makes this transaction's own parent write conflict instead.
        if reservation.snapshot_guard(stored.as_ref()) != CreatePublicationGuardStep::Stage {
            return Err(ApplyError::Domain(SandboxStoreError::Unavailable(
                "Create publication reservation was replaced".into(),
            )));
        }
        let result = phases.publish_terminal_in_session(write, session).await?;
        let stored = match create_publication_parent(
            CreatePublicationParent::Written {
                write: result,
                snapshot: stored,
            },
            same_create_parent,
        ) {
            CreatePublicationParentStep::Return(result) => return Ok(result),
            CreatePublicationParentStep::Decode(stored) => stored,
            CreatePublicationParentStep::Conflict => {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            CreatePublicationParentStep::Publish => {
                unreachable!("only a decoded parent can authorize companions")
            }
        };
        let mut snapshot =
            crate::store::sandboxes::read_sandbox(&stored).map_err(ApplyError::Domain)?;
        snapshot.hydrate_operation_lease(parent.operation_lease().cloned());
        if create_publication_parent::<(), _, _>(
            CreatePublicationParent::Decoded {
                original: parent,
                retained: &snapshot,
            },
            same_create_parent,
        ) != CreatePublicationParentStep::Publish
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        let mut events = match lineage {
            CreateSuccessLineage::Cold(workspace, _, _) => {
                let mut events = store
                    .publish_cold_workspace(session, &stored, workspace)
                    .await?;
                events.extend(
                    super::super::super::admission::publish_additional_workspaces(
                        store, session, &stored, parent, ctx, at,
                    )
                    .await?,
                );
                events
            }
            CreateSuccessLineage::Prepared(receipt) => {
                store
                    .publish_prepared_children(session, ctx, receipt, at)
                    .await?
            }
        };
        settle_create_guard(store, session, custody, parent, ctx, credential).await?;
        crate::store::fresh_machine_origin::activate(store, &snapshot, active, &ctx.lease, session)
            .await?;
        events.push(SandboxEventKind::StatusChanged {
            from: SandboxStatus::Provisioning,
            to: SandboxStatus::Active,
        });
        for kind in events {
            let event = crate::store::sandbox_events::append_in_transaction(
                store,
                session,
                &parent.id,
                at.to_owned(),
                kind,
            )
            .await?;
            crate::store::sandbox_usage::lifecycle_event(
                store,
                session,
                &event,
                Some(parent.revision),
            )
            .await?;
        }
        Ok(result)
    }
}

// formal: blocked — Compare the original Sandbox and the decoded snapshot after restoring the original numbered lease. | Sandbox aggregate equality | fenced_timeout::create_publication_parent_rules::create_publication_parent | store::native_prepared::adoption::publication::publication_session::tests::a_changed_create_parent_refuses_all_companion_writes
fn same_create_parent(original: &Sandbox, retained: &Sandbox) -> bool {
    original == retained
}

// formal: blocked — Apply the existing jitter and sample the clock on each side of the wait selected by the rule. | Async timer and clock | fenced_timeout::create_terminal_store_rules::create_publication_retry | sandbox::worker_tests::execution_tests::b2_mongo_contracts::phase_c_identity::write_conflict::cold_phase_c_write_conflict_retries_while_renewed_custody_is_live
async fn retry_create_publication(ctx: &OperationContext, attempt: usize, max: usize) -> bool {
    let deadline = ctx.lease.deadline_at_ms;
    if create_publication_retry(attempt, max, deadline, CreateRetryObservation::BeforeDelay)
        != CreateRetryStep::ReadDelay
    {
        return false;
    }
    let delay = transient_retry_delay(attempt);
    // Renewal can extend custody past the expiry captured at Phase C entry,
    // and the guarded publication checks the stored lease against `$$NOW`.
    // Only the fixed operation deadline bounds another attempt here.
    let now = || mongodb::bson::DateTime::now().timestamp_millis();
    if create_publication_retry(
        attempt,
        max,
        deadline,
        CreateRetryObservation::BeforeSleep {
            now_ms: now(),
            delay_ms: delay.as_millis() as i64,
        },
    ) != CreateRetryStep::Sleep
    {
        return false;
    }
    tokio::time::sleep(delay).await;
    if create_publication_retry(
        attempt,
        max,
        deadline,
        CreateRetryObservation::AfterSleep { now_ms: now() },
    ) != CreateRetryStep::Retry
    {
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
