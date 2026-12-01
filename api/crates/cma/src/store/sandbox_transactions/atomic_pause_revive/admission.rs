use crate::sandbox::worker::fenced_timeout::RollbackCause;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_events;
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, signed, unsigned, wait_for_reconciliation,
    CommitOutcome, MongoSandboxStore,
};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::{read_sandbox, sandbox_replacement_fields};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AdmissionRequest, MajorOpKind};
use layer2_core::sandbox::store::{
    apply_sandbox_lifecycle_command, SandboxLifecycleAgentMutation, SandboxLifecycleCommand,
    SandboxLifecycleCommandApplication, SandboxLifecycleCommandDisposition,
    SandboxLifecycleCommandKind, SandboxLifecycleCommandOutcome, SandboxLifecycleCommandResult,
    SandboxStoreError,
};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentStatus, Sandbox, SandboxEvent, SandboxEventKind, SandboxReviveCause,
    SandboxStatus,
};
use layer2_core::{sandbox_shard_id, DeterministicKeyTree};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::super::transaction::{retained_operation_fields, validate_retained_admission};
use super::{
    command_apply_error, conflict, corrupt, db_unavailable, domain_error, guarded_error,
    numeric_matches, RetainedAgentPublication, RetainedPause, RetainedPauseCause,
    ReviveCredentialRenewal, SameImageRevive,
};

struct LifecycleCommandReceipt {
    event: SandboxEvent,
    digest: String,
}

impl MongoSandboxStore {
    pub(in crate::store) async fn commit_retained_lifecycle_command(
        &self,
        current: &Sandbox,
        command: &SandboxLifecycleCommand,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        let scope = TransactionScope::start(&mut session)
            .await
            .map_err(db_unavailable)?;
        let (result, receipt) = match self.stage_lifecycle_command(scope, current, command).await {
            Ok(staged) => staged,
            Err(error) => {
                let _ = session.abort_guarded().await;
                return Err(match error {
                    ApplyError::Driver(error) if is_confirmed_body_retry(&error) => {
                        SandboxStoreError::Conflict
                    }
                    error => domain_error(error),
                });
            }
        };
        let Some(receipt) = receipt else {
            session.abort_guarded().await.map_err(db_unavailable)?;
            return Ok(result);
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {}
            CommitOutcome::Retry(_) => return Err(SandboxStoreError::Conflict),
            CommitOutcome::Failed(error) => return Err(db_unavailable(error)),
            CommitOutcome::Unknown(error) => {
                self.confirm_lifecycle_command(&session, receipt, error)
                    .await?;
            }
        }
        self.sandbox_admitted.notify_one();
        Ok(result)
    }

    async fn confirm_lifecycle_command(
        &self,
        session: &ClientSession,
        receipt: LifecycleCommandReceipt,
        error: mongodb::error::Error,
    ) -> Result<(), SandboxStoreError> {
        let at = session
            .operation_time()
            .ok_or_else(|| db_unavailable(error.clone()))?;
        let client = self.client.clone();
        let events = self.sandbox_events.clone();
        let predicate = doc! {
            "_id": sandbox_events::event_id(&receipt.event.sandbox_id, receipt.event.seq),
            "lifecycle_command_receipt": receipt.digest,
        };
        let row = wait_for_reconciliation("Sandbox lifecycle command", async move {
            let mut session = client.start_session().await?;
            session.advance_operation_time(at);
            events
                .find_one(predicate)
                .session(&mut session)
                .read_concern(ReadConcern::majority())
                .await
        })
        .await
        .map_err(SandboxStoreError::Unavailable)?
        .map_err(db_unavailable)?
        .ok_or_else(|| db_unavailable(error))?;
        if sandbox_events::read_event(&row)? != receipt.event {
            return Err(SandboxStoreError::Corrupt(
                "Sandbox lifecycle receipt disagrees with its event".into(),
            ));
        }
        Ok(())
    }

    async fn stage_lifecycle_command(
        &self,
        mut scope: TransactionScope<'_>,
        expected: &Sandbox,
        command: &SandboxLifecycleCommand,
    ) -> Result<
        (
            SandboxLifecycleCommandResult,
            Option<LifecycleCommandReceipt>,
        ),
        ApplyError,
    > {
        if expected.id != command.sandbox_id || expected.owner != command.owner {
            return Err(ApplyError::Domain(SandboxStoreError::NotFound));
        }
        if command
            .expected_revision
            .is_some_and(|revision| revision != expected.revision)
        {
            return Err(conflict());
        }
        let row = scope
            .find_one(
                &self.sandboxes,
                doc! { "_id": expected.id.as_str(), "owner": expected.owner.as_str() },
            )
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        if read_sandbox(&row).map_err(ApplyError::Domain)? != *expected {
            return Err(conflict());
        }
        let fresh = match (&command.kind, expected.status) {
            (SandboxLifecycleCommandKind::Pause { .. }, SandboxStatus::Active) => {
                Some((AdmissionRequest::Pause, MajorOpKind::PauseSandbox))
            }
            (SandboxLifecycleCommandKind::Revive { .. }, SandboxStatus::Paused) => {
                Some((AdmissionRequest::Revive, MajorOpKind::ReviveSandbox))
            }
            _ => None,
        };
        let lease = if let Some((_, kind)) = fresh {
            let shard = sandbox_shard_id(expected.id.as_str());
            let member = self
                .sandbox_admission_routing()
                .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
                .and_then(|view| {
                    view.owner_of(shard)
                        .map(|member| member.instance_id.clone())
                })
                .ok_or_else(|| {
                    ApplyError::Domain(SandboxStoreError::Unavailable(
                        "Sandbox lifecycle placement is unavailable".into(),
                    ))
                })?;
            let operation_id =
                DeterministicKeyTree::new(expected.id.as_str(), "lifecycle", expected.revision)
                    .supervisor_operation_key(match kind {
                        MajorOpKind::PauseSandbox => "pause.admit",
                        _ => "revive.admit",
                    })
                    .to_string();
            Some(
                self.retained_successor(&row, kind, &operation_id, &member)
                    .await?,
            )
        } else {
            None
        };
        let (candidate, event) =
            match apply_sandbox_lifecycle_command(expected.clone(), command, lease.clone())
                .map_err(ApplyError::Domain)?
            {
                SandboxLifecycleCommandApplication::Accepted(outcome) => {
                    return Ok((SandboxLifecycleCommandResult::Accepted(outcome), None));
                }
                SandboxLifecycleCommandApplication::NotEligible(sandbox) => {
                    return Ok((SandboxLifecycleCommandResult::NotEligible(sandbox), None));
                }
                SandboxLifecycleCommandApplication::Commit { sandbox, event, .. } => {
                    (sandbox, event)
                }
            };
        let (session, sandbox) = if let (Some((admission, _)), Some(lease)) = (fresh, lease) {
            validate_retained_admission(&row, expected, admission)?;
            let epoch = retained_command_epoch(&row, expected)?;
            match &command.kind {
                SandboxLifecycleCommandKind::Pause { notice } => {
                    self.stage_pause_cohort(
                        scope,
                        expected,
                        &row,
                        RetainedPause {
                            operation_id: &lease.op_id,
                            owner_member: &lease.owner_member,
                            owner_epoch: epoch,
                            at: &command.requested_at,
                            cause: RetainedPauseCause::Manual,
                            notice: notice.clone(),
                        },
                        &lease,
                    )
                    .await?
                }
                SandboxLifecycleCommandKind::Revive { cause } => {
                    let session = scope.release();
                    let reviving = self
                        .stage_same_image_revive(
                            session,
                            expected,
                            &row,
                            SameImageRevive {
                                operation_id: &lease.op_id,
                                owner_member: &lease.owner_member,
                                owner_epoch: epoch,
                                cause: *cause,
                                at: &command.requested_at,
                                pending_followup_update: None,
                            },
                            &lease,
                        )
                        .await?;
                    (session, reviving)
                }
            }
        } else {
            let session = scope.release();
            self.stage_lifecycle_cancellation(session, &row, expected, &candidate, &event)
                .await?;
            (session, candidate)
        };
        let previous = row
            .get_i64("last_seq")
            .map_err(|error| corrupt(error.to_string()))?;
        let seq = unsigned(previous, "sandbox event sequence")
            .map_err(corrupt)?
            .checked_add(1)
            .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
        let event = SandboxEvent {
            sandbox_id: sandbox.id.clone(),
            seq,
            appended_at: command.requested_at.clone(),
            kind: event,
        };
        // Keep the exact result in the event's durable receipt so a worker
        // can advance the Sandbox while an ambiguous commit is reconciled.
        let digest =
            layer2_core::profiles::content_digest(&(&sandbox, sandbox.operation_lease(), &event))
                .map_err(|error| corrupt(error.to_string()))?;
        let marked = self
            .sandbox_events
            .update_one(
                doc! { "_id": sandbox_events::event_id(&event.sandbox_id, event.seq) },
                doc! { "$set": { "lifecycle_command_receipt": &digest } },
            )
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        if marked.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::SequenceConflict));
        }
        let outcome = SandboxLifecycleCommandOutcome {
            sandbox,
            disposition: SandboxLifecycleCommandDisposition::Scheduled,
        };
        Ok((
            SandboxLifecycleCommandResult::Accepted(outcome),
            Some(LifecycleCommandReceipt { event, digest }),
        ))
    }

    async fn stage_lifecycle_cancellation(
        &self,
        session: &mut ClientSession,
        row: &Document,
        expected: &Sandbox,
        next: &Sandbox,
        event: &SandboxEventKind,
    ) -> Result<(), ApplyError> {
        let old_lease = expected.in_flight_operation().ok_or_else(conflict)?;
        let new_lease = next.in_flight_operation().ok_or_else(conflict)?;
        let old_custody = row.get("op_lease").cloned().ok_or_else(conflict)?;
        let predicate = lifecycle_admission_filter(
            expected.id.as_str(),
            Some(old_lease.op_fence),
            expected.status.as_str(),
            doc! {
                "owner": expected.owner.as_str(),
                "revision": signed(expected.revision, "predecessor revision").map_err(corrupt)?,
                "owner_epoch": row.get("owner_epoch").cloned().unwrap_or(Bson::Null),
                "op_lease": old_custody,
                "channel_reuse_cleanup_execution": { "$exists": false },
            },
        )
        .map_err(guarded_error)?;
        let predicate = crate::store::work_publication::sandbox(predicate, expected.id.as_str())
            .map_err(ApplyError::Domain)?;
        let mut fields = sandbox_replacement_fields(next).map_err(ApplyError::Domain)?;
        if matches!(event, SandboxEventKind::PauseCancellationRequested { .. }) {
            fields.insert(
                "op_lease.phase",
                bson::serialize_to_bson(&new_lease.phase)
                    .map_err(|error| corrupt(error.to_string()))?,
            );
            fields.insert(
                "op_rollback_cause",
                bson::serialize_to_bson(&RollbackCause::EffectRefused)
                    .map_err(|error| corrupt(error.to_string()))?,
            );
        }
        let advanced = self
            .sandboxes
            .update_one(
                crate::store::work_schema::query(predicate),
                doc! { "$set": fields },
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if advanced.matched_count != 1 {
            return Err(conflict());
        }
        crate::store::sandbox_usage::save::record_saved(self, session, next, expected.revision)
            .await?;
        sandbox_events::append_in_transaction(
            self,
            session,
            &next.id,
            next.updated_at.clone(),
            event.clone(),
        )
        .await?;
        Ok(())
    }
}

fn retained_command_epoch(row: &Document, current: &Sandbox) -> Result<u64, ApplyError> {
    let raw = match row.get("owner_epoch") {
        Some(Bson::Int32(epoch)) => i64::from(*epoch),
        Some(Bson::Int64(epoch)) => *epoch,
        None | Some(Bson::Null) if current.operation_lease().is_none() => 1,
        _ => return Err(conflict()),
    };
    u64::try_from(raw)
        .ok()
        .filter(|epoch| *epoch > 0)
        .ok_or_else(conflict)
}

fn has_active_agent_operation(row: &Document) -> bool {
    match row.get("op_lease") {
        None | Some(Bson::Null) => false,
        Some(Bson::Document(lease)) => {
            lease.len() != 1
                || !lease
                    .get_i64("op_fence")
                    .or_else(|_| lease.get_i32("op_fence").map(i64::from))
                    .is_ok_and(|fence| fence > 0)
        }
        Some(_) => true,
    }
}

impl MongoSandboxStore {
    /// Stage the parent of Op 6 in the session used to settle its children.
    /// Inactivity and SpendStop callers must fence their policy and quiet-work
    /// evidence in that same session before committing.
    pub(in crate::store) async fn stage_retained_pause(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: RetainedPause<'_>,
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        let row = self
            .read_retained_admission(session, expected, AdmissionRequest::Pause)
            .await?;
        let lease = self
            .retained_successor(
                &row,
                MajorOpKind::PauseSandbox,
                request.operation_id,
                request.owner_member,
            )
            .await?;
        let pausing = self
            .stage_retained_pause_parent(session, expected, &row, request, &lease)
            .await?;
        Ok((pausing, lease))
    }

    async fn stage_retained_pause_parent(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        row: &Document,
        request: RetainedPause<'_>,
        lease: &ActiveOpLease,
    ) -> Result<Sandbox, ApplyError> {
        let (cause, eligible_at) = match request.cause {
            RetainedPauseCause::Manual => ("manual", Bson::Null),
            RetainedPauseCause::Inactivity { eligible_at } => {
                let at = layer2_core::seconds_from_rfc3339(request.at).ok_or_else(conflict)?;
                if layer2_core::seconds_from_rfc3339(eligible_at).is_none_or(|time| time > at)
                    || expected.profile.always_on == Some(true)
                {
                    return Err(conflict());
                }
                ("inactivity", Bson::from(eligible_at))
            }
            RetainedPauseCause::SpendStop => ("spend_stop", Bson::Null),
        };
        let runtime = expected.runtime.as_ref().ok_or_else(conflict)?;
        let generation = runtime
            .provision_generation
            .filter(|generation| *generation > 0)
            .ok_or_else(conflict)?;
        let generation = signed(generation, "runtime generation").map_err(corrupt)?;
        if runtime.runtime_version.is_empty()
            || row
                .get("runtime_generation")
                .is_some_and(|value| value != &Bson::Null && !numeric_matches(value, generation))
        {
            return Err(conflict());
        }
        let mut next = expected.clone();
        next.begin_pause(request.at.into(), request.notice, lease.clone())
            .map_err(|_| conflict())?;
        if self
            .legacy_reuse_blocks_quiescence(expected, &next, session)
            .await
            .map_err(ApplyError::Driver)?
        {
            return Err(conflict());
        }
        let mut fields = retained_operation_fields(row, &next, request.owner_epoch)?;
        fields.insert("runtime_generation", generation);
        fields.insert("runtime_image", &runtime.runtime_version);
        fields.insert("op_pause_cause", cause);
        fields.insert("op_pause_eligible_at", eligible_at);
        let original = crate::sandbox::worker::fenced_timeout::QuiescenceTarget::RetainedRuntime {
            runtime_id: runtime.runtime_id.clone(),
            boot_id: runtime.boot_id.clone().ok_or_else(conflict)?,
            home_identity: next
                .retained_home_recovery()
                .ok_or_else(conflict)?
                .home_identity
                .clone(),
        };
        fields.insert(
            "op_quiescence_target",
            bson::serialize_to_bson(&original).map_err(|error| corrupt(error.to_string()))?,
        );
        fields.insert("op_revive_credential_renewal", Bson::Null);
        next.hydrate_operation_lease(Some(lease.clone()));
        self.stage_retained_operation(session, expected, row, &next, lease, fields)
            .await?;
        Ok(next)
    }

    /// Stage Op 6, its parked Agents, and the exact active-turn cutoffs in
    /// one transaction. The caller adds the control receipt or policy fence
    /// before committing and wakes the scheduler only after confirmation.
    pub(in crate::store) async fn stage_retained_pause_with_agents<'session>(
        &self,
        mut scope: crate::store::agent_log_segments::transaction_scope::TransactionScope<'session>,
        expected: &Sandbox,
        request: RetainedPause<'_>,
    ) -> Result<(&'session mut ClientSession, Sandbox, ActiveOpLease), ApplyError> {
        let parent = scope
            .find_one(
                &self.sandboxes,
                doc! {"_id": expected.id.as_str(), "owner": expected.owner.as_str()},
            )
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        validate_retained_admission(&parent, expected, AdmissionRequest::Pause)?;
        let lease = self
            .retained_successor(
                &parent,
                MajorOpKind::PauseSandbox,
                request.operation_id,
                request.owner_member,
            )
            .await?;
        let (session, pausing) = self
            .stage_pause_cohort(scope, expected, &parent, request, &lease)
            .await?;
        Ok((session, pausing, lease))
    }

    async fn stage_pause_cohort<'session>(
        &self,
        mut scope: crate::store::agent_log_segments::transaction_scope::TransactionScope<'session>,
        expected: &Sandbox,
        parent: &Document,
        request: RetainedPause<'_>,
        lease: &ActiveOpLease,
    ) -> Result<(&'session mut ClientSession, Sandbox), ApplyError> {
        use crate::store::agent_log_segments::read_format;
        use crate::store::agents::read_agent;
        use layer2_core::sandbox::AgentLogEntry;

        let rows = self.retained_agents_in_scope(
            &mut scope,
            doc! {
                "sandbox_id": expected.id.as_str(),
                "status": {"$in": ["starting", "ready", "working", "waiting_approval", "paused"]},
            },
        ).await?;
        let agent_sequence = rows
            .iter()
            .map(read_agent)
            .collect::<Result<Vec<_>, _>>()
            .map_err(ApplyError::Domain)?;
        if !matches!(request.cause, RetainedPauseCause::Manual)
            && rows.iter().zip(&agent_sequence).any(|(row, agent)| {
                !matches!(agent.status, AgentStatus::Ready | AgentStatus::Paused)
                    || agent.conversation.active_turn.is_some()
                    || !agent.work.is_settled()
                    || has_active_agent_operation(row)
                    || agent.requested_stop_reason.is_some()
                    || !agent.conversation.queued_messages.is_empty()
            })
        {
            return Err(conflict());
        }
        let mut changes = Vec::with_capacity(rows.len());
        for (row, previous) in rows.iter().zip(&agent_sequence) {
            if previous.sandbox_id != expected.id || previous.owner != expected.owner {
                return Err(corrupt(
                    "Pause Agent lineage differs from the parent".into(),
                ));
            }
            // Startup has its own admission and waits for an Active Sandbox.
            // Preserve it across both Pause and cancellation.
            if matches!(previous.status, AgentStatus::Starting | AgentStatus::Paused) {
                if previous.conversation.active_turn.is_some()
                    || previous.conversation.turn_timeout.is_some()
                {
                    return Err(conflict());
                }
                continue;
            }
            let change = prepare_parked_agent(previous, request.at)?;
            let segmented = read_format(row).map_err(ApplyError::Domain)?.is_some();
            if segmented {
                self.publish_retained_agent_in_scope(
                    &mut scope,
                    lease,
                    previous,
                    &change,
                    request.at,
                    RetainedAgentPublication::PauseAdmission,
                )
                .await?;
            }
            changes.push((row, previous, change, segmented));
        }

        let at = request.at;
        let session = scope.release();
        let pausing = self
            .stage_retained_pause_parent(session, expected, parent, request, lease)
            .await?;
        for (row, previous, change, segmented) in changes {
            let child_fence = self
                .fence_paused_agent(session, row, previous, &change, lease, at, segmented)
                .await?;
            if let Some((index, kind)) = change
                .logs
                .iter()
                .enumerate()
                .find(|(_, kind)| matches!(kind, AgentLogKind::TurnInterrupted { .. }))
            {
                let cutoff = AgentLogEntry {
                    agent_id: previous.id.clone(),
                    seq: previous
                        .conversation
                        .last_seq
                        .checked_add(index as u64 + 1)
                        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?,
                    appended_at: at.to_owned(),
                    kind: kind.clone(),
                };
                self.settle_pause_turn(session, lease, previous, child_fence, &cutoff)
                    .await
                    .map_err(command_apply_error)?;
            }
        }
        Ok((session, pausing))
    }

    /// Park the exact idle cohort after the caller stages guarded Op 8 admission.
    /// The caller commits the returned session together with the update receipt.
    pub(in crate::store) async fn park_idle_retained_update_agents<'session>(
        &self,
        mut scope: crate::store::agent_log_segments::transaction_scope::TransactionScope<'session>,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
        at: &str,
    ) -> Result<&'session mut ClientSession, ApplyError> {
        use super::guarded_error;
        use crate::store::agent_log_segments::read_format;
        use crate::store::agents::read_agent;
        use cma_am_mongo_primitives::guarded::FenceCheck;

        if lease.op_kind != MajorOpKind::UpdateSandboxImage
            || scope
                .check_lifecycle_fence(&self.sandboxes, sandbox.id.as_str(), lease.op_fence)
                .await
                .map_err(guarded_error)?
                != FenceCheck::Current
        {
            return Err(conflict());
        }
        let parent = scope
            .find_one(
                &self.sandboxes,
                doc! {
                    "_id": sandbox.id.as_str(), "owner": sandbox.owner.as_str(),
                    "op_lease.op_id": &lease.op_id,
                    "op_lease.op_fence": signed(lease.op_fence, "Sandbox fence").map_err(corrupt)?,
                    "op_lease.op_kind": "update_sandbox_image",
                    "op_lease.phase": "executing",
                },
            )
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let observed =
            crate::store::sandboxes::read_sandbox(&parent).map_err(ApplyError::Domain)?;
        if observed != *sandbox {
            return Err(conflict());
        }
        let rows = self.retained_agents_in_scope(&mut scope, doc! {
            "sandbox_id": sandbox.id.as_str(),
            "status": {"$in": ["starting", "ready", "working", "waiting_approval", "paused"]},
        }).await?;
        let mut parked = Vec::with_capacity(rows.len());
        for row in &rows {
            let agent = read_agent(row).map_err(ApplyError::Domain)?;
            if agent.sandbox_id != sandbox.id
                || agent.owner != sandbox.owner
                || agent.status != AgentStatus::Ready
                || agent.conversation.active_turn.is_some()
                || agent.conversation.turn_timeout.is_some()
                || !agent.work.is_settled()
                || has_active_agent_operation(row)
                || agent.requested_stop_reason.is_some()
                || !agent.conversation.queued_messages.is_empty()
            {
                return Err(conflict());
            }
            let change = prepare_parked_agent(&agent, at)?;
            let segmented = read_format(row).map_err(ApplyError::Domain)?.is_some();
            if segmented {
                self.publish_retained_agent_in_scope(
                    &mut scope,
                    lease,
                    &agent,
                    &change,
                    at,
                    RetainedAgentPublication::UpdateAdmission,
                )
                .await?;
            }
            parked.push((row, agent, change, segmented));
        }
        let session = scope.release();
        for (row, agent, change, segmented) in parked {
            self.fence_paused_agent(session, row, &agent, &change, lease, at, segmented)
                .await?;
        }
        Ok(session)
    }

    /// Admit Op 7 alongside the caller's receipt, after its authorization and
    /// release checks. The caller owns the transaction and any post-commit wake.
    pub(in crate::store) async fn admit_same_image_revive(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: SameImageRevive<'_>,
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        let row = self
            .read_retained_admission(session, expected, AdmissionRequest::Revive)
            .await?;
        let lease = self
            .retained_successor(
                &row,
                MajorOpKind::ReviveSandbox,
                request.operation_id,
                request.owner_member,
            )
            .await?;
        let next = self
            .stage_same_image_revive(session, expected, &row, request, &lease)
            .await?;
        Ok((next, lease))
    }

    async fn stage_same_image_revive(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        row: &Document,
        request: SameImageRevive<'_>,
        lease: &ActiveOpLease,
    ) -> Result<Sandbox, ApplyError> {
        let image = expected
            .retained_runtime_binding()
            .map(|binding| binding.runtime_version.as_str())
            .ok_or_else(conflict)?;
        if !crate::agent_lifecycle::valid_immutable_image(image)
            || request.pending_followup_update.is_some_and(|target| {
                target == image || request.cause != SandboxReviveCause::ExplicitRequest
            })
        {
            return Err(conflict());
        }
        let saved_generation = match row.get("runtime_generation") {
            None | Some(Bson::Null) => 0,
            Some(Bson::Int32(value)) => u64::try_from(*value)
                .map_err(|_| corrupt("negative Sandbox runtime generation".into()))?,
            Some(Bson::Int64(value)) => u64::try_from(*value)
                .map_err(|_| corrupt("negative Sandbox runtime generation".into()))?,
            Some(_) => return Err(corrupt("invalid Sandbox runtime generation".into())),
        };
        let generation = saved_generation
            .max(expected.lifecycle.runtime_generation_high_water)
            .checked_add(1)
            .ok_or_else(conflict)?;
        let mut next = expected.clone();
        next.begin_revive(request.cause, request.at.into(), lease.clone())
            .map_err(|_| conflict())?;
        next.lifecycle.runtime_generation_high_water = generation;
        next.hydrate_pending_followup_update(request.pending_followup_update.map(str::to_owned))
            .map_err(|_| conflict())?;
        let mut fields = retained_operation_fields(row, &next, request.owner_epoch)?;
        fields.insert(
            "runtime_generation",
            signed(generation, "runtime generation").map_err(corrupt)?,
        );
        fields.insert("runtime_image", image);
        if let Some(target) = next.pending_followup_update() {
            fields.insert("pending_followup_update", target);
        }
        let renewal = ReviveCredentialRenewal::capture(&next, lease.deadline_at_ms)?;
        fields.insert(
            "op_revive_credential_renewal",
            bson::serialize_to_bson(&renewal).map_err(|error| corrupt(error.to_string()))?,
        );
        next.hydrate_operation_lease(Some(lease.clone()));
        self.stage_retained_operation(session, expected, row, &next, lease, fields)
            .await?;
        self.fence_retained_agents_without_a_lease(session, &next, lease)
            .await?;
        Ok(next)
    }
}

fn prepare_parked_agent(
    current: &Agent,
    at: &str,
) -> Result<SandboxLifecycleAgentMutation, ApplyError> {
    let mut agent = current.clone();
    let mut logs = Vec::with_capacity(2);
    logs.extend(agent.conversation.interrupt_active_turn());
    agent.conversation.turn_timeout = None;
    agent
        .transition(AgentStatus::Paused, at.to_owned(), None)
        .map_err(|_| conflict())?;
    logs.push(AgentLogKind::StatusChanged {
        from: current.status,
        to: AgentStatus::Paused,
    });
    agent.conversation.last_seq = agent
        .conversation
        .last_seq
        .checked_add(logs.len() as u64)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    agent.work.settle(at.to_owned());
    agent.work.next_fence = agent.work.next_fence.checked_add(1).ok_or_else(conflict)?;
    agent
        .validate_conversation()
        .map_err(|error| corrupt(error.to_string()))?;
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent,
        logs,
    })
}
