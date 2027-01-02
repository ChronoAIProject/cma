//! Reserve the Purge of a startup that rolls back, and hold a startup until its next attempt.
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::{Confirmed, QuiescenceTarget};
use layer2_core::{
    profiles::content_digest,
    sandbox::{
        store::{AGENT_RUNTIME_STARTUP_HOLD, AGENT_RUNTIME_STARTUP_HOLD_DETAIL},
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, TypedFailure,
    },
};
use layer3_adapter::wire::v4::{MutationProvenance, OpenAgentCompletePayload, RuntimeIdentity};
use mongodb::bson::{deserialize_from_bson, doc, serialize_to_bson, Bson, DateTime, Document};

use super::{
    application::{AgentProof, ClaimedRows, ReadLog, StartingLog},
    attempt::rules::with_value,
    claim::StartupCustody,
    notice::evidence::matches_startup_record,
    projection::{
        binding_matches,
        classification::{invalid, ApplyError},
        publish_starting_change,
    },
};
use crate::{
    agent_log_segments::{
        log_store::AgentLogs,
        publication,
        read_observation::ReadPort,
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
        writer_plan::AppendCapacity,
    },
    agent_log_storage::publication_admission::PublicationIdentity,
    agent_stop_evidence::rules::required_value,
    conversation_checkpoint_storage::carry_fields,
    conversation_terminal_text::rules::next_sequence,
    guarded::{check_fence, lifecycle_admission_filter, transition_with_fence_where},
    rules::increment_attempt,
    sandbox_storage::agent_records::agent_replacement_fields,
    sandbox_transactions::operation_phase_rules::{confirmed_transition, fence_refusal},
    startup_open::{record_skills, RESOLVED_SKILLS, SKILL_FAILURE, WORKTREE_REFUSAL},
};

#[doc(hidden)]
pub mod rules;
use rules::{
    hold_step, open_pin, open_pin_fits, reservation_kept, wait_until, HoldStep, OpenPin,
    OpenTarget, StoredHold,
};

/// The hold that a startup leaves on its Agent between two attempts.
pub const STARTUP_HOLD: &str = "startup_runtime_hold";

/// What a hold asks of the application.
pub struct HoldSteps<A> {
    pub claimed: ClaimedRows<A>,
    pub complete_log: ReadLog<A>,
}

/// The Purge that a rollback may send to its receiver.
pub struct ReservedPurge {
    pub authority_fence: u64,
    pub provenance: MutationProvenance,
    pub open_payload_sha256: Option<String>,
}

impl StartupCustody<'_> {
    // formal: core — Compare the stored Agent with the claimed one and its first message binding. | BSON, MongoDB driver and the application's skill policy | The binding is read only for a matching record. | agent_log_segments::startup_failure::notice::evidence::rules::startup_record_matches
    pub async fn matches_claimed_agent<A>(
        &self,
        store: &A,
        proof: &AgentProof<A>,
        scope: &mut TransactionScope<'_>,
        row: &Document,
        current: &Agent,
    ) -> Result<bool, ApplyError> {
        let (claimed, read) = (&self.claim.agent, proof.read_binding);
        let matches = matches_startup_record(row, current, self.claim, proof.check_skills)?;
        Ok(matches && binding_matches(store, read, scope, current, claimed).await?)
    }

    // formal: core — Purge under the next fence, at the receiver and home of the claim. | Layer 2 home attachment and Runtime API identity | An operation without an Agent slot or its original home is corrupt. | conversation_terminal_text::rules::next_sequence
    pub fn purge_plan(&self) -> Result<ReservedPurge, ApplyError> {
        let lease = &self.context.lease;
        let QuiescenceTarget::AgentSlot { boot_id, .. } = &self.context.quiescence_target else {
            return Err(invalid("Agent rollback requires a slot target"));
        };
        let home = self.claim.sandbox.lifecycle.home.as_ref();
        let home = home
            .and_then(|home| home.attachment())
            .ok_or_else(|| invalid("Agent rollback requires its original home"))?;
        Ok(ReservedPurge {
            authority_fence: next_sequence(lease.op_fence)
                .ok_or_else(|| invalid("Purge fence overflow"))?,
            open_payload_sha256: None,
            provenance: MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: self.context.sandbox_id.to_string(),
                    generation: self.context.runtime_generation,
                    home_identity: home.identity().map_err(invalid)?,
                    boot_id: boot_id.clone(),
                },
                workspace_id: Some(self.claim.workspace.id.to_string()),
            },
        })
    }

    // formal: core — Encode the reservation of this Purge in its original fields. | BSON | The fences and the receiver come from the plan. | conversation_terminal_text::rules::next_sequence
    pub fn reservation(&self) -> Result<Document, ApplyError> {
        let lease = &self.context.lease;
        let QuiescenceTarget::AgentSlot { runtime_id, .. } = &self.context.quiescence_target else {
            return Err(invalid("Agent rollback requires a slot target"));
        };
        let plan = self.purge_plan()?;
        Ok(doc! {
            "operation_id": &lease.op_id,
            "originating_fence": signed(lease.originating_fence(), "original Agent fence").map_err(invalid)?,
            "write_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "authority_fence": signed(plan.authority_fence, "Purge fence").map_err(invalid)?,
            "receiver_epoch": signed(self.context.owner_epoch, "receiver epoch").map_err(invalid)?,
            "action_key": self.context.quiescence_key().as_str(),
            "runtime_id": runtime_id,
            "open_receiver": serialize_to_bson(&plan.provenance).map_err(invalid)?,
            "open_action_key": self.context.keys().supervisor_operation_key("open_agent_complete").as_str(),
            "slot": self.claim.agent.id.as_str(),
        })
    }

    // formal: core — Record the digest of the stored Open request, and what the startup found before it. | BSON and content digest | The presence of the pin names its own rule, open_pin. Skills and both refusals are copied as they are stored. | agent_log_segments::startup_failure::reservation::rules::open_pin_fits
    pub fn bind_open_pin(
        &self,
        row: &Document,
        reservation: &Document,
    ) -> Result<Document, ApplyError> {
        let (request, receiver) = (
            row.get("startup_open_payload"),
            row.get("startup_open_provenance"),
        );
        let digest = match open_pin(request, receiver) {
            OpenPin::None => Bson::Null,
            OpenPin::Stored(request, receiver) => {
                let request: OpenAgentCompletePayload =
                    deserialize_from_bson(request.clone()).map_err(invalid)?;
                let receiver: MutationProvenance =
                    deserialize_from_bson(receiver.clone()).map_err(invalid)?;
                self.require_own_open(&request, &receiver, reservation)?;
                Bson::String(content_digest(&request).map_err(invalid)?)
            }
            OpenPin::Incomplete => return Err(invalid("Agent Open pin is incomplete")),
        };
        let mut reservation = reservation.clone();
        reservation.insert("open_payload_sha256", digest);
        if let Some(skills) = record_skills(row) {
            reservation.insert(RESOLVED_SKILLS, skills);
        }
        for refusal in [SKILL_FAILURE, WORKTREE_REFUSAL] {
            if let Some(stored) = row.get(refusal) {
                reservation.insert(refusal, stored);
            }
        }
        Ok(reservation)
    }

    // formal: core — Require the stored Open request of this claim. | Runtime API payload | The request key comes from the reservation, everything else from the claim. | agent_log_segments::startup_failure::reservation::rules::open_pin_fits
    fn require_own_open(
        &self,
        request: &OpenAgentCompletePayload,
        receiver: &MutationProvenance,
        reservation: &Document,
    ) -> Result<(), ApplyError> {
        let claim = self.claim;
        let resources = &request.resources;
        let stored = OpenTarget {
            key: Some(&request.rt_op_id),
            agent: resources.agent_id.as_str(),
            workspace: &resources.worktree.workspace,
            worktree: &resources.worktree.name,
            base: Some(resources.base.as_str()),
        };
        let claimed = OpenTarget {
            key: reservation.get_str("open_action_key").ok(),
            agent: claim.agent.id.as_str(),
            workspace: &claim.workspace.name,
            worktree: &claim.worktree.name,
            base: claim.workspace.resolved_commit.as_deref(),
        };
        let own = self.purge_plan()?.provenance;
        let same = |stored: &MutationProvenance, claimed: &MutationProvenance| stored == claimed;
        if !open_pin_fits((receiver, &own), &stored, &claimed, same) {
            return Err(invalid("Agent Open pin does not match the Purge target"));
        }
        Ok(())
    }

    /// An operation may write its own reservation again. A successor of the same rollback may
    /// advance the authority of its receiver.
    // formal: core — Reserve the Purge on the claimed Agent and return what was written. | MongoDB driver | The scope, the fence and a stored checkout refusal end the step before any row is compared. The filter keeps a reservation of another operation. Only an applied write returns its reservation. | agent_log_segments::startup_failure::attempt::rules::with_value
    pub async fn write_reservation<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        claimed: &ClaimedRows<A>,
        scope: &mut TransactionScope<'_>,
        reservation: &Document,
    ) -> Result<Confirmed<Document>, ApplyError> {
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let fence = self.context.lease.op_fence;
        let id = self.claim.agent.id.as_str();
        let mut filter = self.live_filter()?;
        filter.insert("op_rollback_cause", doc! {"$exists": true});
        let held = check_fence(store.agents, scope.session(), id, fence).await?;
        if let Some(refused) = fence_refusal(held) {
            return Ok(refused);
        }
        let Some(row) = scope.find_one(store.agents, filter.clone()).await? else {
            return Ok(Confirmed::Superseded);
        };
        if row.contains_key(WORKTREE_REFUSAL) {
            return Ok(Confirmed::Superseded);
        }
        let reservation = self.bind_open_pin(&row, reservation)?;
        let current = P::read_agent(&row)?;
        if !self
            .matches_claimed_agent(store.application, &claimed.agent, scope, &row, &current)
            .await?
            || !self
                .pin_hierarchy(store.application, &claimed.parents, scope, &current)
                .await?
        {
            return Ok(Confirmed::Superseded);
        }
        filter.insert("$or", self.replaceable(&reservation)?);
        let outcome = transition_with_fence_where(
            store.agents,
            scope.session(),
            id,
            fence,
            "starting",
            filter,
            doc! {"$set": {"startup_purge_reservation": &reservation}},
        )
        .await?;
        Ok(with_value(confirmed_transition(outcome), reservation))
    }

    // formal: core — Find the reservation that this operation sent, with the same startup around it. | MongoDB driver | No row, no reservation and changed rows are all not found. A lost scope or fence is known. | agent_log_segments::startup_failure::reservation::rules::reservation_kept
    pub async fn read_reservation<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        claimed: &ClaimedRows<A>,
        scope: &mut TransactionScope<'_>,
        sent: &Document,
    ) -> Result<Option<Confirmed<ReservedPurge>>, ApplyError> {
        if !(self.scope_is_current)() {
            return Ok(Some(Confirmed::Superseded));
        }
        let fence = self.context.lease.op_fence;
        let id = self.claim.agent.id.as_str();
        let held = check_fence(store.agents, scope.session(), id, fence).await?;
        if let Some(refused) = fence_refusal(held) {
            return Ok(Some(refused));
        }
        let mut filter = self.live_filter()?;
        filter.insert("op_rollback_cause", doc! {"$exists": true});
        filter.insert("startup_purge_reservation", sent);
        let Some(row) = scope.find_one(store.agents, filter).await? else {
            return Ok(None);
        };
        let stored = row.get_document("startup_purge_reservation").ok();
        let same = |stored: &Document, sent: &Document| stored == sent;
        let refused = row.contains_key(WORKTREE_REFUSAL);
        if !reservation_kept(refused, stored, sent, same)
            || self.bind_open_pin(&row, &self.reservation()?)? != *sent
        {
            return Ok(None);
        }
        let current = P::read_agent(&row)?;
        if !self
            .matches_claimed_agent(store.application, &claimed.agent, scope, &row, &current)
            .await?
            || !self
                .hierarchy_unchanged(store.application, claimed.parents.read, scope, &current)
                .await?
        {
            return Ok(None);
        }
        Ok(Some(Confirmed::Replayed(self.reserved_plan(sent)?)))
    }

    // formal: core — Return the plan with the digest that its reservation recorded. | BSON | A startup that opened no Agent has no digest. | conversation_terminal_text::rules::next_sequence
    pub fn reserved_plan(&self, reservation: &Document) -> Result<ReservedPurge, ApplyError> {
        let digest = reservation.get_str("open_payload_sha256").ok();
        Ok(ReservedPurge {
            open_payload_sha256: digest.map(str::to_owned),
            ..self.purge_plan()?
        })
    }

    // formal: core — Encode the reservations that this one may replace. | BSON | A reservation without its receiver or its digest is refused. The server compares every field. | agent_stop_evidence::rules::required_value
    fn replaceable(&self, reservation: &Document) -> Result<Vec<Document>, ApplyError> {
        let lease = &self.context.lease;
        Ok(vec![
            doc! {"startup_purge_reservation": {"$exists": false}},
            doc! {"startup_purge_reservation": reservation},
            doc! {"startup_purge_reservation.operation_id": &lease.op_id,
            "startup_purge_reservation.runtime_id": reservation.get_str("runtime_id").map_err(invalid)?,
            "startup_purge_reservation.open_receiver": required_value(reservation.get("open_receiver"), invalid("Missing reserved receiver"))?,
            "startup_purge_reservation.open_action_key": reservation.get_str("open_action_key").map_err(invalid)?,
            "startup_purge_reservation.slot": self.claim.agent.id.as_str(),
            "startup_purge_reservation.open_payload_sha256": required_value(reservation.get("open_payload_sha256"), invalid("Missing reserved Open digest"))?,
            "startup_purge_reservation.write_fence": {"$lt": signed(lease.op_fence, "Agent fence").map_err(invalid)?}},
        ])
    }

    // formal: core — Hold the startup until its next attempt and return the filter of the written row. | BSON and MongoDB driver | The fence and the claimed rows are checked before the hold is planned. | agent_log_segments::startup_failure::reservation::rules::hold_step
    pub async fn write_hold<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        steps: &HoldSteps<A>,
        scope: &mut TransactionScope<'_>,
        retry_not_before_ms: i64,
    ) -> Result<Confirmed<Document>, ApplyError> {
        let lease = &self.context.lease;
        let id = self.claim.agent.id.as_str();
        let held = check_fence(store.agents, scope.session(), id, lease.op_fence).await?;
        if let Some(refused) = fence_refusal(held) {
            return Ok(refused);
        }
        let predicate = self.live_filter()?;
        let Some(row) = scope.find_one(store.agents, predicate.clone()).await? else {
            return Ok(Confirmed::Superseded);
        };
        let current = P::read_agent(&row)?;
        if !self
            .matches_claimed_agent(
                store.application,
                &steps.claimed.agent,
                scope,
                &row,
                &current,
            )
            .await?
            || !self
                .pin_hierarchy(store.application, &steps.claimed.parents, scope, &current)
                .await?
        {
            return Ok(Confirmed::Superseded);
        }
        let hold = self.next_hold(&row, &current, retry_not_before_ms)?;
        let next = &hold.next;
        let mut fields = agent_replacement_fields(next)?;
        carry_fields(&row, &current, next, &mut fields)?;
        fields.insert(STARTUP_HOLD, &hold.marker);
        let live_until = row
            .get_document("op_lease")
            .and_then(|lease| lease.get_i64("lease_until_ms"))
            .map_err(invalid)?;
        fields.insert(
            "op_lease.lease_until_ms",
            wait_until(live_until, hold.due_ms),
        );
        let keys = self.context.keys();
        let operation = PublicationIdentity {
            key: keys
                .supervisor_operation_key(&format!("startup_hold_{}", hold.revision))
                .to_string(),
            fingerprint: publication::request_digest(&hold.marker)?,
            appended_at: next.updated_at.clone(),
        };
        let input = PublicationInput {
            operation: &operation,
            current: &current,
            next,
            logs: hold.log.as_slice(),
            capacity: hold.capacity,
            result_digest: publication::result_digest(&hold.marker)?,
        };
        let status = AgentStatus::Starting.as_str();
        let filter = lifecycle_admission_filter(id, Some(lease.op_fence), status, predicate)?;
        let aggregate = AggregateUpdate { fields, filter };
        let log = StartingLog {
            store,
            complete: steps.complete_log,
        };
        publish_starting_change(&log, scope, &row, input, aggregate).await?;
        Ok(Confirmed::Applied(doc! {
            "_id": id, "revision": hold.revision, "status": "starting",
            "op_lease.op_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "work_ready_at": &next.work.ready_at, "record.work.ready_at": &next.work.ready_at,
            "record.work.attempts": i64::from(next.work.attempts),
            (STARTUP_HOLD): hold.marker,
        }))
    }

    /// An expired operation is due for rollback even if the policy would normally defer another
    /// Open attempt beyond that point.
    // formal: core — Plan the next attempt with the one log row of this startup. | BSON time and Layer 2 Agent | The wait names its own rule, wait_until, and the attempts theirs, increment_attempt. A marker of another operation is corrupt. | agent_log_segments::startup_failure::reservation::rules::hold_step
    fn next_hold(
        &self,
        row: &Document,
        current: &Agent,
        retry_not_before_ms: i64,
    ) -> Result<StartupHold, ApplyError> {
        let lease = &self.context.lease;
        let due_ms = wait_until(retry_not_before_ms, lease.deadline_at_ms);
        let ready_at = DateTime::from_millis(due_ms)
            .try_to_rfc3339_string()
            .map_err(invalid)?;
        let mut next = current.clone();
        next.revision =
            next_sequence(next.revision).ok_or_else(|| invalid("Agent revision overflow"))?;
        next.work.attempts = increment_attempt(next.work.attempts);
        next.updated_at = layer2_core::now_rfc3339().max(current.updated_at.clone());
        next.work.ready_at = ready_at;
        let origin = signed(lease.originating_fence(), "original Agent fence").map_err(invalid)?;
        let stored = row.get(STARTUP_HOLD).map(stored_hold).transpose()?;
        let last = current.conversation.last_seq;
        let (position, log, capacity) = match hold_step(stored, &lease.op_id, origin, last) {
            HoldStep::Keep(position) => (position, None, AppendCapacity::Normal),
            HoldStep::Append(position) => {
                next.conversation.last_seq = position;
                let entry = hold_entry(&next);
                let position = signed(position, "Agent startup hold sequence").map_err(invalid)?;
                (position, Some(entry), AppendCapacity::StopOrFailure)
            }
            HoldStep::OtherOperation => {
                return Err(invalid("Startup hold belongs to a different operation"));
            }
            HoldStep::LogFull => return Err(invalid("Agent sequence overflow")),
        };
        let revision = signed(next.revision, "Agent retry revision").map_err(invalid)?;
        Ok(StartupHold {
            marker: doc! {
                "operation_id": &lease.op_id, "originating_fence": origin,
                "marker_seq": position, "retry_not_before_ms": retry_not_before_ms,
                "attempts": i64::from(next.work.attempts), "revision": revision,
            },
            next,
            log,
            capacity,
            revision,
            due_ms,
        })
    }
}

/// The planned hold of a startup with its Agent and its log row.
struct StartupHold {
    next: Agent,
    /// Only the first hold of a startup writes a row.
    log: Option<AgentLogEntry>,
    capacity: AppendCapacity,
    marker: Document,
    revision: i64,
    due_ms: i64,
}

// formal: core — Read the hold of an earlier attempt. | BSON | A value that is no document is refused. The fields are returned as stored. | agent_stop_evidence::rules::required_value
fn stored_hold(stored: &Bson) -> Result<StoredHold<'_>, ApplyError> {
    let marker = required_value(stored.as_document(), invalid("Invalid startup hold"))?;
    Ok(StoredHold {
        position: marker.get_i64("marker_seq").map_err(invalid)?,
        operation: marker.get_str("operation_id").ok(),
        origin: marker.get_i64("originating_fence").ok(),
    })
}

// formal: no decision — Name the capacity that the startup waits for in its log.
fn hold_entry(agent: &Agent) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: agent.updated_at.clone(),
        kind: AgentLogKind::LifecycleCapacityExhausted {
            failure: TypedFailure {
                class: AGENT_RUNTIME_STARTUP_HOLD.into(),
                detail: AGENT_RUNTIME_STARTUP_HOLD_DETAIL.into(),
            },
        },
    }
}
