use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{
        agent_io::{AdmittedAgentCommand, AgentResponseStatus, CommandDispatch},
        store::{open_send_rules::SendState, AgentMessageSnapshot, StaleTurnSettlement},
        AgentOperationDelivery, AgentOperationKind, AgentStatus, Sandbox, SandboxStatus,
    },
    seconds_from_rfc3339, AgentId,
};
use mongodb::{
    bson::{deserialize_from_bson, doc, DateTime, Document},
    options::{Hint, ReadConcern},
};

use super::{scan::QUERY_DEADLINE, ProofBudget, ScanError, StaleTurnStore};
use crate::{
    sandbox::LiveAgentTarget,
    store::{
        agent_commands::{records, targeted_control},
        agent_conversation_store::checkpoint,
        agents::read_agent,
        sandboxes::read_sandbox,
    },
};

pub(super) mod progress;
mod rules;
use progress::Progress;
use rules::{
    hold_name, quiet_turn, unconfirmed_turn, CheckpointEvidence, OpenSend, TurnQuiet,
    NO_PROGRESS_SECONDS, STOP_GRACE_SECONDS,
};

pub(super) const MAX_DOCUMENT_BYTES: i64 = 128 * 1024;
pub(super) const MAX_TURN_ROWS: u64 = progress::MAX_ROWS;

#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) struct Candidate {
    pub command: AgentCommandId,
    pub interrupt: Option<AgentCommandId>,
    agent: AgentId,
    turn: u64,
    generation: u64,
}

pub(crate) enum Observation {
    Progressing,
    Hold(&'static str),
    Quiet {
        target: LiveAgentTarget,
        age: u64,
        evidence: Box<QuietTurn>,
    },
}

pub(crate) struct QuietTurn {
    pub prewrite_only: bool,
    pub snapshot: AgentMessageSnapshot,
    pub parent: Sandbox,
    pub command: AdmittedAgentCommand,
}

impl Candidate {
    pub(crate) fn from_row(row: &Document, now: DateTime) -> Option<Self> {
        let record = row.get_document("record").ok()?;
        let envelope = record
            .get_document("receipt")
            .ok()?
            .get_document("envelope")
            .ok()?;
        let kind = envelope
            .get_document("command")
            .ok()?
            .get_str("type")
            .ok()?;
        let work = record.get_document("work").ok()?;
        let dispatch = work.get_document("dispatch").ok()?;
        let started = seconds_from_rfc3339(dispatch.get_str("fenced_at").ok()?)?;
        let turn = positive(dispatch, "turn_sequence")?;
        let generation = positive(dispatch, "runtime_generation")?;
        let age = clock_seconds(now).checked_sub(started)?;
        let id = AgentCommandId(bounded_key(row, "_id")?);
        let (command, interrupt) = match kind {
            "message" if age >= NO_PROGRESS_SECONDS => (id, None),
            "message" if age >= STOP_GRACE_SECONDS && delivery(work) == Some("dispatch_fenced") => {
                (id, None)
            }
            // The writer of this send has ended, so there is nothing to wait for.
            "message" if delivery(work) == Some("recovery_required") => (id, None),
            "interrupt"
                if age >= STOP_GRACE_SECONDS
                    && row.get_str("status").ok()? == "in_progress"
                    // Stop is recorded as dispatch_fenced in the command ledger.
                    // The Agent operation must independently prove WriteConfirmed.
                    && matches!(delivery(work), Some("dispatch_fenced" | "write_confirmed"))
                    && positive(row.get_document("turn_cancel").ok()?, "turn_sequence")?
                        == turn =>
            {
                let target = bounded_key(
                    row.get_document("explicit_control").ok()?,
                    "response_command_id",
                )?;
                if target == id.as_str() {
                    return None;
                }
                (AgentCommandId(target), Some(id))
            }
            _ => return None,
        };
        Some(Self {
            command,
            interrupt,
            agent: AgentId(bounded_key(row, "agent_id")?),
            turn,
            generation,
        })
    }

    /// The delivery of the row's own send, for the choice of the check.
    // formal: blocked — Decode the stored delivery of a row and hand it to the shared rule. | BSON decoder | A value that cannot be read counts as closed, so nothing is asked about it. | store::stale_turns::evidence::tests::an_unacknowledged_dispatch_can_seek_proof_only_with_terminal_reconciliation
    pub(crate) fn send_state(row: &Document) -> SendState {
        row.get_document("record")
            .and_then(|record| record.get_document("work"))
            .ok()
            .and_then(delivery)
            .and_then(|stored| deserialize_from_bson::<AgentOperationDelivery>(stored.into()).ok())
            .map_or(SendState::Closed, AgentOperationDelivery::send_state)
    }

    // formal: core — Hold a row before any investigation. Also decided by store::stale_turns::evidence::rules::hold_name. | store::stale_turns::evidence::rules::early_hold
    pub(crate) fn early_hold(row: &Document, can_ask: bool) -> Option<&'static str> {
        let send = open_send(Self::send_state(row));
        rules::early_hold(row.get_str("status").ok(), send, can_ask).map(hold_name)
    }
}

// formal: blocked — Name the state of a send for the rules. | Layer 2 send state | The type has no specification in this crate. | store::stale_turns::evidence::rules_tests::every_send_state_keeps_its_name
fn open_send(state: SendState) -> OpenSend {
    match state {
        SendState::Fenced => OpenSend::Fenced,
        SendState::Unclear => OpenSend::Unclear,
        SendState::Received => OpenSend::Received,
        SendState::Closed => OpenSend::Closed,
    }
}

fn delivery(work: &Document) -> Option<&str> {
    work.get_document("observation")
        .ok()
        .and_then(|observation| observation.get_str("delivery").ok())
        .or_else(|| work.get_document("dispatch").ok()?.get_str("delivery").ok())
}

impl StaleTurnStore {
    pub(crate) async fn observe(
        &self,
        candidate: &Candidate,
        now: DateTime,
        budget: &mut ProofBudget,
    ) -> Result<Observation, ScanError> {
        self.observe_checkpoint(candidate, now, budget, false).await
    }

    pub(crate) async fn observe_for_terminal(
        &self,
        candidate: &Candidate,
        now: DateTime,
        budget: &mut ProofBudget,
    ) -> Result<Observation, ScanError> {
        self.observe_checkpoint(candidate, now, budget, true).await
    }

    async fn observe_checkpoint(
        &self,
        candidate: &Candidate,
        now: DateTime,
        budget: &mut ProofBudget,
        read_existing_seal: bool,
    ) -> Result<Observation, ScanError> {
        let mut snapshot = self.store.client.start_session().snapshot(true).await?;
        let Some(command) = self
            .store
            .agent_commands
            .find_one(doc! {"_id": candidate.command.as_str()})
            .projection(budget.projection(MAX_DOCUMENT_BYTES))
            .read_concern(ReadConcern::snapshot())
            .session(&mut snapshot)
            .max_time(QUERY_DEADLINE)
            .await?
        else {
            return Ok(Observation::Hold("command_unavailable"));
        };
        let command = records::read(&budget.take_row(command)?).map_err(|_| ScanError::Invalid)?;
        if command.status.is_terminal() {
            return Ok(Observation::Hold("canonical_result"));
        }
        let envelope = &command.receipt.envelope;
        let Some(dispatch) = command.work.dispatch.as_ref() else {
            return Ok(Observation::Hold("delivery_uncertain"));
        };
        if envelope.agent_id != candidate.agent
            || envelope.command_id != candidate.command
            || envelope.command.kind() != AgentOperationKind::SendMessage
            || !candidate.matches_dispatch(dispatch)
        {
            return Ok(Observation::Hold("identity_changed"));
        }
        if command.status == AgentResponseStatus::WaitingAction {
            return Ok(Observation::Hold("approval_pending"));
        }
        let Some(row) = self
            .store
            .agents
            .find_one(doc! {"_id": candidate.agent.as_str()})
            .projection(budget.projection(MAX_DOCUMENT_BYTES))
            .read_concern(ReadConcern::snapshot())
            .session(&mut snapshot)
            .max_time(QUERY_DEADLINE)
            .await?
        else {
            return Ok(Observation::Hold("agent_unavailable"));
        };
        let row = budget.take_row(row)?;
        let agent = read_agent(&row)?;
        if command.status != AgentResponseStatus::InProgress
            || !StaleTurnSettlement::delivery_allows_probe(&agent, &command, dispatch)
        {
            return Ok(Observation::Hold("delivery_uncertain"));
        }
        let conversation = &agent.conversation;
        if conversation.active_turn != Some(candidate.turn)
            || conversation.runtime_generation != Some(candidate.generation)
            || !StaleTurnSettlement::owner_matches(&envelope.owner, &agent)
        {
            return Ok(Observation::Hold("identity_changed"));
        }
        if agent.status == AgentStatus::WaitingApproval {
            return Ok(Observation::Hold("approval_pending"));
        }
        if agent.status != AgentStatus::Working
            || conversation.operation.as_ref().is_some_and(|operation| {
                StaleTurnSettlement::operation_blocks(
                    operation,
                    dispatch,
                    candidate.turn,
                    candidate.generation,
                )
            })
        {
            return Ok(Observation::Hold("agent_control_pending"));
        }
        if let Some(id) = &candidate.interrupt {
            if !read_existing_seal {
                return Ok(Observation::Hold("agent_control_pending"));
            }
            let Some(control) = self
                .store
                .agent_commands
                .find_one(doc! {"_id": id.as_str()})
                .projection(budget.projection(MAX_DOCUMENT_BYTES))
                .read_concern(ReadConcern::snapshot())
                .session(&mut snapshot)
                .max_time(QUERY_DEADLINE)
                .await?
            else {
                return Ok(Observation::Hold("identity_changed"));
            };
            if !targeted_control::matches_requested_stop(
                &budget.take_row(control)?,
                &agent,
                &command,
                id,
            ) {
                return Ok(Observation::Hold("agent_control_pending"));
            }
        }
        // An owner's Stop can wait for this send. It has not reached the runtime
        // and must not hold back the question that can end the turn.
        let awaiting_input = StaleTurnSettlement::awaiting_input(&agent, &command);
        let pending_control = self
            .store
            .agent_commands
            .find_one(other_controls(
                &candidate.agent,
                candidate.interrupt.as_ref(),
                unconfirmed_turn(read_existing_seal, awaiting_input, Some(candidate.turn)),
            ))
            .projection(doc! {"_id": 0, "found": {"$literal": true}})
            .read_concern(ReadConcern::snapshot())
            .session(&mut snapshot)
            .max_time(QUERY_DEADLINE)
            .await?;
        if pending_control.is_some() {
            return Ok(Observation::Hold("agent_control_pending"));
        }
        let Some(conversation_id) = &conversation.conversation_id else {
            return Ok(Observation::Hold("identity_changed"));
        };
        let Some(parent) = self
            .store
            .sandboxes
            .find_one(doc! {"_id": agent.sandbox_id.as_str()})
            .projection(budget.projection(MAX_DOCUMENT_BYTES))
            .read_concern(ReadConcern::snapshot())
            .session(&mut snapshot)
            .max_time(QUERY_DEADLINE)
            .await?
        else {
            return Ok(Observation::Hold("parent_unavailable"));
        };
        let parent = read_sandbox(&budget.take_row(parent)?)?;
        if parent.owner != agent.owner
            || parent.status != SandboxStatus::Active
            || parent.credential.pending.is_some()
            || parent.in_flight_operation().is_some()
        {
            return Ok(Observation::Hold("parent_control_pending"));
        }
        if parent
            .runtime
            .as_ref()
            .is_none_or(|runtime| runtime.boot_id.is_none())
        {
            return Ok(Observation::Hold("runtime_identity_unavailable"));
        }

        let checkpoint = checkpoint::read(&row)?;
        if let Some(checkpoint) = &checkpoint {
            if !checkpoint.matches(&agent)
                || (!checkpoint.assembly.is_empty()
                    && (!read_existing_seal || checkpoint.output.is_none()))
            {
                return Ok(Observation::Hold("output_uncommitted"));
            }
        }
        // Both formats retain the same Agent log rows. These projected fields
        // are diagnostic only and never stand in for the recorder's proof.
        let head = conversation.last_seq;
        if head
            .checked_sub(candidate.turn)
            .is_none_or(|length| length >= progress::MAX_ROWS)
        {
            return Ok(Observation::Hold("history_budget"));
        }
        let mut cursor = self
            .store
            .agent_log
            .find(doc! {"agent_id": candidate.agent.as_str(), "seq": {
                "$gte": i64::try_from(candidate.turn).map_err(|_| ScanError::Invalid)?,
                "$lte": i64::try_from(head).map_err(|_| ScanError::Invalid)?,
            }})
            .sort(doc! {"seq": 1})
            .hint(Hint::Name("agent_log_sequence".into()))
            .projection(progress::projection())
            .max_time(QUERY_DEADLINE)
            .limit(-(progress::MAX_ROWS as i64))
            .batch_size(progress::MAX_ROWS as u32)
            .read_concern(ReadConcern::snapshot())
            .session(&mut snapshot)
            .await?;
        let mut progress = Progress::new(candidate.turn, &candidate.command);
        let mut stream = cursor.stream(&mut snapshot);
        while let Some(row) = stream.try_next().await? {
            budget.charge_row(&row)?;
            progress.observe(&row)?;
        }
        let age = match progress.finish(head, clock_seconds(now)) {
            Ok(age) => age,
            Err(reason) => return Ok(Observation::Hold(reason)),
        };
        let quiet = quiet_turn(
            age,
            candidate.interrupt.is_some(),
            read_existing_seal,
            awaiting_input,
            conversation
                .operation
                .as_ref()
                .map(|operation| open_send(operation.state.send_state())),
            checkpoint.as_ref().map(|checkpoint| CheckpointEvidence {
                assembling: !checkpoint.assembly.is_empty(),
                sealed: checkpoint.output.is_some(),
            }),
        );
        let TurnQuiet::Quiet { prewrite_only } = quiet else {
            return Ok(Observation::Progressing);
        };
        Ok(Observation::Quiet {
            target: LiveAgentTarget {
                agent_id: candidate.agent.clone(),
                conversation_id: conversation_id.clone(),
                runtime_generation: candidate.generation,
            },
            age,
            evidence: Box::new(QuietTurn {
                prewrite_only,
                snapshot: AgentMessageSnapshot { agent, checkpoint },
                parent,
                command,
            }),
        })
    }
}

/// Find a control that may still act on this Agent. `unconfirmed_turn` leaves
/// out a Stop of that turn as long as it has no dispatch of its own.
pub(super) fn other_controls(
    agent: &AgentId,
    stop: Option<&AgentCommandId>,
    unconfirmed_turn: Option<u64>,
) -> Document {
    let mut query = doc! {
        "agent_id": agent.as_str(),
        "status": {"$in": ["queued", "in_progress", "waiting_action"]},
        "record.receipt.envelope.command.type": {"$ne": "message"},
    };
    if let Some(id) = stop {
        query.insert("_id", doc! {"$ne": id.as_str()});
    }
    if let Some(turn) = unconfirmed_turn.and_then(|turn| i64::try_from(turn).ok()) {
        query.insert(
            "$nor",
            vec![doc! {
                "record.receipt.envelope.command.type": "interrupt",
                "record.target_turn": turn,
                "record.work.dispatch": null,
            }],
        );
    }
    query
}

impl Candidate {
    fn matches_dispatch(&self, dispatch: &CommandDispatch) -> bool {
        dispatch.claim.command_id == self.command
            && dispatch.claim.agent_id == self.agent
            && dispatch.turn_sequence == self.turn
            && dispatch.runtime_generation == self.generation
    }
}

pub(super) fn positive(document: &Document, field: &str) -> Option<u64> {
    let value = match document.get(field)? {
        mongodb::bson::Bson::Int32(value) => i64::from(*value),
        mongodb::bson::Bson::Int64(value) => *value,
        _ => return None,
    };
    u64::try_from(value).ok().filter(|value| *value != 0)
}

fn bounded_key(row: &Document, field: &str) -> Option<String> {
    let value = row.get_str(field).ok()?;
    (!value.is_empty() && value.len() <= 256).then(|| value.to_owned())
}

fn clock_seconds(now: DateTime) -> u64 {
    u64::try_from(now.timestamp_millis().max(0)).unwrap_or(0) / 1000
}

#[cfg(test)]
#[path = "evidence/rules_tests.rs"]
mod rules_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_targeted_stop_can_probe_before_the_idle_timeout() {
        let row = |kind: &str, delivery: &str, turn: i64| {
            doc! {
                "_id": "control", "agent_id": "agent", "status": "in_progress",
                "record": {
                    "receipt": {"envelope": {"command": {"type": kind}}},
                    "work": {"dispatch": {
                        "fenced_at": "2026-01-01T00:00:00Z", "delivery": "dispatch_fenced",
                        "turn_sequence": 21, "runtime_generation": 3,
                    }, "observation": {"delivery": delivery}},
                },
                "explicit_control": {"response_command_id": "source"},
                "turn_cancel": {"turn_sequence": turn},
            }
        };
        let now = |age| {
            DateTime::from_millis(
                (seconds_from_rfc3339("2026-01-01T00:00:00Z").unwrap() + age) as i64 * 1000,
            )
        };
        let mut stop = row("interrupt", "write_confirmed", 21);
        stop.get_document_mut("record")
            .unwrap()
            .get_document_mut("work")
            .unwrap()
            .remove("observation");
        assert!(Candidate::from_row(&stop, now(STOP_GRACE_SECONDS - 1)).is_none());
        let probe = now(STOP_GRACE_SECONDS);
        let candidate = Candidate::from_row(&stop, probe).unwrap();
        assert_eq!(candidate.command.as_str(), "source");
        assert_eq!(candidate.interrupt.unwrap().as_str(), "control");
        assert_eq!((candidate.turn, candidate.generation), (21, 3));
        for other in [
            row("message", "write_confirmed", 21),
            row("interrupt", "write_confirmed", 20),
            row("interrupt", "pre_write_failed", 21),
            row("interrupt", "recovery_required", 21),
            row("steer", "write_confirmed", 21),
        ] {
            assert!(Candidate::from_row(&other, probe).is_none());
        }
        let pending = row("message", "dispatch_fenced", 21);
        assert!(Candidate::from_row(&pending, now(STOP_GRACE_SECONDS - 1)).is_none());
        assert!(Candidate::from_row(&pending, probe).is_some());
        let unclear = row("message", "recovery_required", 21);
        assert!(Candidate::from_row(&unclear, now(0)).is_some());
        stop.remove("turn_cancel");
        assert!(Candidate::from_row(&stop, probe).is_none());
    }

    #[test]
    fn an_unacknowledged_dispatch_can_seek_proof_only_with_terminal_reconciliation() {
        let projected = |status: &str, observation: &str| {
            doc! {
                "status": status,
                "record": {"work": {"dispatch": {"delivery": "dispatch_fenced"},
                    "observation": {"delivery": observation}}}
            }
        };
        let fenced = projected("in_progress", "dispatch_fenced");
        assert_eq!(Candidate::early_hold(&fenced, true), None);
        assert_eq!(
            Candidate::early_hold(&fenced, false),
            Some("delivery_uncertain")
        );
        let no_observation = doc! {"status": "in_progress", "record": {"work": {
        "dispatch": {"delivery": "dispatch_fenced"}}}};
        assert_eq!(Candidate::early_hold(&no_observation, true), None);
        assert_eq!(
            Candidate::early_hold(&projected("waiting_action", "dispatch_fenced"), true),
            Some("approval_pending")
        );
        let unclear = projected("in_progress", "recovery_required");
        assert_eq!(Candidate::early_hold(&unclear, true), None);
        assert_eq!(
            Candidate::early_hold(&unclear, false),
            Some("delivery_uncertain")
        );
        assert_eq!(Candidate::send_state(&unclear), SendState::Unclear);
        let received = projected("in_progress", "write_confirmed");
        assert_eq!(Candidate::early_hold(&received, false), None);
        for unreadable in [doc! {}, projected("in_progress", "unknown value")] {
            assert_eq!(Candidate::send_state(&unreadable), SendState::Closed);
        }
        for state in ["pre_write_failed", "runtime_lost", "unknown value"] {
            assert_eq!(
                Candidate::early_hold(&projected("in_progress", state), true),
                Some("delivery_uncertain")
            );
        }
    }
}
