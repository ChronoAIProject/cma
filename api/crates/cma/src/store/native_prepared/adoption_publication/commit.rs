//! Commit Create Phase C with the retained operation and receipt.
use super::publication_session::{PublicationSession, Reservation};
use super::{unavailable, CreateSuccessLineage};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::agent_log_segments::admission::admit_pinned;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_admission::atomic_create::settle_create_guard;
use crate::store::sandbox_mongo::{
    commit_transaction, confirm_precommit_abort, is_transaction_write_conflict,
    transient_retry_delay, CommitOutcome, MongoSandboxStore,
};
use crate::store::sandbox_transactions::{ApplyError, MongoSandboxPhases, SandboxTerminalWrite};
use crate::store::MongoSandboxCredentialStore;
use cma_core_store::agent_admission::roster::{self, RosterSteps};
use cma_core_store::create_progress::{settle_create_work, CREATE_PUBLICATION_AT};
use layer2_core::sandbox::lifecycle::OpExecPhase;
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
                    if failure.confirmed_fence_abort {
                        self.clear_publication_session(ctx, &recorded).await;
                        if retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await {
                            continue;
                        }
                    }
                    return Err(unavailable(failure.error));
                }
            };
            let steps = RosterSteps {
                stage: |body: &CreatePublication<'_>, session| Box::pin(body.stage(session)),
                admit_agent: admit_pinned,
            };
            let staged = roster::publish(self, &body, steps, pinned, &mut scope).await;
            let session = scope.release();
            let result = match staged {
                Ok(Ok(result)) => Ok(result),
                Ok(Err(refusal)) => {
                    // The roster is part of this publication: an Active parent
                    // never publishes with an empty pinned slot. Confirm the
                    // abort, then fail closed with the refusal.
                    if !confirm_precommit_abort(session).await {
                        return Err(SandboxStoreError::Unavailable(
                            "Create publication abort is unconfirmed after a roster refusal".into(),
                        ));
                    }
                    self.clear_publication_session(ctx, &recorded).await;
                    tracing::warn!(
                        sandbox_id = %parent.id,
                        error = %refusal,
                        "Create publication refused its pinned Agents"
                    );
                    return Err(refusal);
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(Confirmed::Applied(())) => {}
                Err(ApplyError::Driver(error)) if is_transaction_write_conflict(&error) => {
                    if confirm_precommit_abort(session).await {
                        self.clear_publication_session(ctx, &recorded).await;
                        if retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await {
                            continue;
                        }
                    }
                    return Err(unavailable(error));
                }
                other => {
                    if !confirm_precommit_abort(session).await {
                        return Err(SandboxStoreError::Unavailable(
                            "Create publication abort is unconfirmed".into(),
                        ));
                    }
                    self.clear_publication_session(ctx, &recorded).await;
                    return other.map_err(|err| match err {
                        ApplyError::Domain(error) => error,
                        ApplyError::Driver(error) => unavailable(error),
                    });
                }
            }
            let result = match commit_transaction(session).await {
                CommitOutcome::Committed => Confirmed::Applied(()),
                CommitOutcome::Unknown(error) => {
                    phases
                        .confirm_terminal_commit(session, &write, error)
                        .await?
                }
                CommitOutcome::Retry(error) if is_transaction_write_conflict(&error) => {
                    self.clear_publication_session(ctx, &recorded).await;
                    if retry_create_publication(ctx, attempt, MAX_ATTEMPTS).await {
                        continue;
                    }
                    return Err(unavailable(error));
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    return Err(unavailable(error))
                }
            };
            // The terminal receipt resolved this attempt; the receipt itself
            // stays byte-identical for replay.
            self.clear_publication_session(ctx, &recorded).await;
            if matches!(result, Confirmed::Applied(()) | Confirmed::Replayed(())) {
                self.notify_sandbox_admitted(&parent.id);
                if matches!(lineage, CreateSuccessLineage::Prepared(_)) {
                    self.agent_parent_ready.notify_waiters();
                    self.notify_agent_admitted(&parent.id);
                } else if !pinned.is_empty() {
                    self.agent_parent_ready.notify_waiters();
                    self.notify_agent_admitted(&parent.id);
                    self.notify_agent_command_admitted_for_sandbox(&parent.id);
                }
            }
            return Ok(result);
        }
        unreachable!("the last publication attempt returns its result")
    }

    pub(crate) fn notify_prepared_agent_command_ready(&self, sandbox_id: &layer2_core::SandboxId) {
        self.notify_agent_command_admitted_for_sandbox(sandbox_id);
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

impl CreatePublication<'_> {
    /// Stage the parent and Workspace writes on the session of the publication.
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
        if !reservation.holds(stored.as_ref()) {
            return Err(ApplyError::Domain(SandboxStoreError::Unavailable(
                "Create publication reservation was replaced".into(),
            )));
        }
        let result = phases.publish_terminal_in_session(write, session).await?;
        if result != Confirmed::Applied(()) {
            return Ok(result);
        }
        let stored = stored.ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
        let current = crate::store::sandboxes::read_sandbox(&stored).map_err(ApplyError::Domain)?;
        let mut snapshot = current.clone();
        snapshot.hydrate_operation_lease(parent.operation_lease().cloned());
        if &snapshot != parent {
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

async fn retry_create_publication(ctx: &OperationContext, attempt: usize, max: usize) -> bool {
    if attempt >= max {
        return false;
    }
    let delay = transient_retry_delay(attempt);
    // Renewal can extend custody past the expiry captured at Phase C entry,
    // and the guarded publication checks the stored lease against `$$NOW`.
    // Only the fixed operation deadline bounds another attempt here.
    let deadline = ctx.lease.deadline_at_ms;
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
