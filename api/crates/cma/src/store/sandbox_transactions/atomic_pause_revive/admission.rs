use crate::store::agent_log_segments::transaction_scope::{
    CreditScope, SandboxControlScope, StoreScope,
};
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::{atomic_update::receiver_epoch, ApplyError};
use cma_core_store::sandbox_transactions::pause_source::can_admit_inactivity_pause;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AdmissionRequest, MajorOpKind};
use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentLogKind, AgentStatus, Sandbox, SandboxReviveCause};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;

use super::super::transaction::{retained_operation_fields, validate_retained_admission};
use super::{
    command_apply_error, conflict, corrupt, numeric_matches, RetainedAgentPublication,
    RetainedPause, RetainedPauseCause, SameImageRevive,
};

pub(super) enum PauseCohortStage<'session> {
    Staged(&'session mut ClientSession, Sandbox),
    Busy,
    StandingUnconfirmed,
}

impl MongoSandboxStore {
    /// Stage the parent of Op 6 in the session used to settle its children.
    /// Inactivity and SpendStop callers must fence their policy and quiet-work
    /// evidence in that same session before committing.
    #[cfg(test)]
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
                None,
            )
            .await?;
        if self
            .core()
            .pending_legacy_reuse(&expected.id, session)
            .await
            .map_err(ApplyError::Driver)?
        {
            return Err(conflict());
        }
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
            RetainedPauseCause::PrepaidFunding => ("prepaid_funding", Bson::Null),
            RetainedPauseCause::Inactivity { eligible_at } => {
                if !can_admit_inactivity_pause(
                    layer2_core::seconds_from_rfc3339(request.at),
                    layer2_core::seconds_from_rfc3339(eligible_at),
                    expected.profile.always_on,
                ) {
                    return Err(conflict());
                }
                ("inactivity", Bson::from(eligible_at))
            }
            RetainedPauseCause::SpendStop => ("spend_stop", Bson::Null),
            RetainedPauseCause::CreditStop(_) => ("credit_stop", Bson::Null),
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
        let mut fields = retained_operation_fields(row, &next, request.owner_epoch)?;
        let observed = signed(request.owner_epoch, "owner epoch").map_err(corrupt)?;
        let epoch = receiver_epoch(row, expected, request.owner_member, observed)?;
        fields.insert("owner_epoch", epoch);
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

    /// Reuse a Mongo clock observation captured before the caller opened the scope.
    pub(in crate::store) async fn stage_retained_pause_with_agents_at<'session>(
        &self,
        mut scope: crate::store::agent_log_segments::transaction_scope::TransactionScope<'session>,
        expected: &Sandbox,
        request: RetainedPause<'_>,
        admitted_at_ms: Option<i64>,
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
                admitted_at_ms,
            )
            .await?;
        let PauseCohortStage::Staged(session, pausing) = self
            .stage_pause_cohort(scope, expected, &parent, request, &lease)
            .await?
        else {
            return Err(conflict());
        };
        Ok((session, pausing, lease))
    }

    pub(super) async fn stage_pause_cohort<'session>(
        &self,
        mut scope: crate::store::agent_log_segments::transaction_scope::TransactionScope<'session>,
        expected: &Sandbox,
        parent: &Document,
        request: RetainedPause<'_>,
        lease: &ActiveOpLease,
    ) -> Result<PauseCohortStage<'session>, ApplyError> {
        use crate::store::agent_log_segments::read_format;
        use crate::store::agents::read_agent;
        use layer2_core::sandbox::AgentLogEntry;

        // A durable command can commit a terminal refusal only before any child has been parked.
        if scope
            .pending_legacy_reuse(self, expected)
            .await
            .map_err(ApplyError::Driver)?
        {
            return Ok(PauseCohortStage::Busy);
        }
        self.verify_pause_profile_roster(&mut scope, expected)
            .await?;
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
        if let RetainedPauseCause::CreditStop(credit) = &request.cause {
            if !super::credit::drain_ready(expected, &agent_sequence, credit.settled)? {
                return Ok(PauseCohortStage::Busy);
            }
            let sandbox_key = credit
                .authority
                .sandbox_key(credit.target)
                .map_err(ApplyError::Domain)?;
            if !scope
                .verify_credit_episode_controls(self, &expected.owner, &sandbox_key, credit.settled)
                .await
                .map_err(command_apply_error)?
            {
                return Ok(PauseCohortStage::Busy);
            }
            if !scope
                .fence_owner_credit_stop(
                    self,
                    &expected.owner,
                    credit.authority.observation,
                    credit.target,
                    super::credit::now_ms()?,
                )
                .await
                .map_err(ApplyError::Driver)?
            {
                return Ok(PauseCohortStage::StandingUnconfirmed);
            }
        }
        if matches!(
            request.cause,
            RetainedPauseCause::Inactivity { .. } | RetainedPauseCause::SpendStop
        ) && agent_sequence.iter().any(|agent| {
            !matches!(agent.status, AgentStatus::Ready | AgentStatus::Paused)
                || agent.conversation.active_turn.is_some()
                || !agent.work.is_settled()
                || agent.requested_stop_reason.is_some()
                || !agent.conversation.queued_messages.is_empty()
        }) {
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
            changes.push((row, previous, change));
        }

        let at = request.at;
        let session = scope.release();
        let pausing = self
            .stage_retained_pause_parent(session, expected, parent, request, lease)
            .await?;
        for (row, previous, change) in changes {
            let child_fence = self
                .fence_paused_agent(session, row, previous, &change, lease, at)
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
        Ok(PauseCohortStage::Staged(session, pausing))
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
            parked.push((row, agent, change));
        }
        let session = scope.release();
        for (row, agent, change) in parked {
            self.fence_paused_agent(session, row, &agent, &change, lease, at)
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
        self.admit_same_image_revive_at(session, expected, request, None)
            .await
    }

    /// Reuse a Mongo clock observation captured before the caller opened the transaction.
    pub(in crate::store) async fn admit_same_image_revive_at(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: SameImageRevive<'_>,
        admitted_at_ms: Option<i64>,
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
                admitted_at_ms,
            )
            .await?;
        let next = self
            .stage_same_image_revive(session, expected, &row, request, &lease)
            .await?;
        Ok((next, lease))
    }

    pub(in crate::store) async fn stage_command_revive(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        row: &Document,
        planned: &Sandbox,
    ) -> Result<(), ApplyError> {
        validate_retained_admission(row, current, AdmissionRequest::Revive)?;
        let lease = planned.in_flight_operation().ok_or_else(conflict)?;
        let next = self
            .stage_same_image_revive(
                session,
                current,
                row,
                SameImageRevive {
                    operation_id: &lease.op_id,
                    owner_member: &lease.owner_member,
                    owner_epoch: super::retained_command_epoch(row)?,
                    cause: SandboxReviveCause::AgentMessage,
                    at: &planned.updated_at,
                    pending_followup_update: None,
                },
                lease,
            )
            .await?;
        if next != *planned {
            return Err(conflict());
        }
        Ok(())
    }

    pub(super) async fn stage_same_image_revive(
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
        if request.pending_followup_update.is_some_and(|target| {
            target == image || request.cause != SandboxReviveCause::ExplicitRequest
        }) {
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
        next.begin_revive(request.at.into(), lease.clone())
            .map_err(|_| conflict())?;
        next.lifecycle.runtime_generation_high_water = generation;
        next.hydrate_pending_followup_update(request.pending_followup_update.map(str::to_owned))
            .map_err(|_| conflict())?;
        self.stage_revive_candidate(session, expected, row, &next, lease, request.owner_epoch)
            .await?;
        Ok(next)
    }
}

fn prepare_parked_agent(
    current: &Agent,
    at: &str,
) -> Result<SandboxLifecycleAgentMutation, ApplyError> {
    let mut agent = current.clone();
    let mut logs = Vec::with_capacity(3);
    logs.extend(agent.conversation.interrupt_active_turn());
    // Nothing that only the outgoing runtime could settle stays open across the park.
    agent.conversation.drop_unresolved_operation();
    let first = agent.conversation.fail_interrupted_first_message(at);
    logs.extend(first.map_err(|error| corrupt(error.to_string()))?);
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

#[cfg(test)]
#[path = "admission_park_tests.rs"]
mod park_tests;
