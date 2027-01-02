//! Read one consistent snapshot of a stale turn and decide whether it is quiet.

use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandDispatch},
        store::{
            open_send_rules::SendState, AgentMessageSnapshot, SandboxStoreError,
            StaleTurnSettlement,
        },
        Agent, AgentOperationDelivery, AgentOperationKind, Sandbox,
    },
    seconds_from_rfc3339, AgentId,
};
use mongodb::{
    bson::{deserialize_from_bson, doc, Bson, DateTime, Document, RawDocumentBuf},
    options::{Hint, ReadConcern},
    ClientSession, Collection,
};

use super::{
    positive,
    progress::{self, TurnReading},
    rules::{TurnKey, PAGE_ROWS},
    scan::QUERY_DEADLINE,
    ScanError,
};
use crate::{agent_commands::records, conversation_checkpoint_storage as checkpoint};

pub mod rules;

use rules::{
    hold_name, key_is_usable, newest_delivery, observe_turn, other_controls_plan, probe_selection,
    unconfirmed_turn, AgentEvidence, CheckpointEvidence, ObserveAction, ObserveStep, OpenSend,
    ParentEvidence, ProbeRow, ProbeSelection, ResponseEvidence, StopRow, TurnIdentity,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Candidate {
    pub command: AgentCommandId,
    pub interrupt: Option<AgentCommandId>,
    agent: AgentId,
    turn: u64,
    generation: u64,
}

/// The result of one observation. `Target` names the live attachment in the application.
pub enum Observation<Target> {
    Progressing,
    Hold(&'static str),
    Quiet {
        target: Target,
        age: u64,
        evidence: Box<QuietTurn>,
    },
}

pub struct QuietTurn {
    pub prewrite_only: bool,
    pub snapshot: AgentMessageSnapshot,
    pub parent: Sandbox,
    pub command: AdmittedAgentCommand,
}

impl Candidate {
    // formal: core — Select the turn that one open command row may probe. | BSON Document and RFC 3339 clock | Project the exact dispatch, the delivery and the cancelled turn, and refuse a row with a malformed field. Also decided by stale_turns::evidence::rules::key_is_usable. | stale_turns::evidence::rules::probe_selection
    pub fn from_row(row: &Document, now: DateTime) -> Option<Self> {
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
        let id = usable_key(row, "_id")?;
        let agent = usable_key(row, "agent_id")?;
        let cancelled = row.get_document("turn_cancel").ok();
        let control = row.get_document("explicit_control").ok();
        let selection = probe_selection(ProbeRow {
            id,
            kind,
            age,
            delivery: delivery(work),
            status: row.get_str("status").ok(),
            turn,
            cancelled_turn: cancelled.and_then(|cancel| positive(cancel, "turn_sequence")),
            target: control.and_then(|control| usable_key(control, "response_command_id")),
        });
        let (command, interrupt) = match selection {
            ProbeSelection::Ignore => return None,
            ProbeSelection::Response => (id, None),
            // Stop is recorded as dispatch_fenced in the command ledger.
            // The Agent operation must independently prove WriteConfirmed.
            ProbeSelection::Stop { response } => (response, Some(AgentCommandId(id.to_owned()))),
        };
        Some(Self {
            command: AgentCommandId(command.to_owned()),
            interrupt,
            agent: AgentId(agent.to_owned()),
            turn,
            generation,
        })
    }

    /// The state of the row's own send. A delivery that cannot be read counts as closed.
    // formal: blocked — Decode the stored delivery of a row and hand it to the shared rule. | BSON decoder | A value that cannot be read counts as closed, so nothing is asked about it. | stale_turns::evidence::tests::an_unacknowledged_dispatch_can_seek_proof_only_with_terminal_reconciliation
    pub fn send_state(row: &Document) -> SendState {
        row.get_document("record")
            .and_then(|record| record.get_document("work"))
            .ok()
            .and_then(delivery)
            .and_then(|stored| deserialize_from_bson::<AgentOperationDelivery>(stored.into()).ok())
            .map_or(SendState::Closed, AgentOperationDelivery::send_state)
    }

    // formal: core — Hold a row before any investigation. | BSON Document | Read the status and the state of the send. Also decided by stale_turns::evidence::rules::hold_name. | stale_turns::evidence::rules::early_hold
    pub fn early_hold(row: &Document, can_ask: bool) -> Option<&'static str> {
        let send = open_send(Self::send_state(row));
        rules::early_hold(row.get_str("status").ok(), send, can_ask).map(hold_name)
    }

    /// The same turn without the Stop that asks about it.
    // formal: no decision — Keep the four facts that identify the turn.
    pub fn turn(&self) -> Self {
        Self {
            interrupt: None,
            ..self.clone()
        }
    }

    // formal: no decision — Start to read the log of this turn.
    pub fn reading(&self) -> TurnReading {
        TurnReading::new(&self.agent, self.turn, &self.command)
    }

    // formal: no decision — Name the exact turn of this candidate.
    fn identity(&self) -> TurnIdentity<'_> {
        TurnIdentity {
            command: self.command.as_str(),
            agent: self.agent.as_str(),
            turn: self.turn,
            generation: self.generation,
        }
    }
}

// formal: no decision — Name the exact turn of a stored dispatch.
fn dispatch_identity(dispatch: &CommandDispatch) -> TurnIdentity<'_> {
    TurnIdentity {
        command: dispatch.claim.command_id.as_str(),
        agent: dispatch.claim.agent_id.as_str(),
        turn: dispatch.turn_sequence,
        generation: dispatch.runtime_generation,
    }
}

#[doc(hidden)]
// formal: blocked — Name the state of a send for the rules. | Layer 2 send state | The type has no specification in this crate. | stale_turn_evidence::every_send_state_keeps_its_name_and_answer
pub fn open_send(state: SendState) -> OpenSend {
    match state {
        SendState::Fenced => OpenSend::Fenced,
        SendState::Unclear => OpenSend::Unclear,
        SendState::Received => OpenSend::Received,
        SendState::Closed => OpenSend::Closed,
    }
}

// formal: core — Read the newest delivery of a work record. | BSON Document | Pass the observed and the dispatched one. | stale_turns::evidence::rules::newest_delivery
fn delivery(work: &Document) -> Option<&str> {
    let stored = |part| {
        work.get_document(part)
            .ok()
            .and_then(|part| part.get_str("delivery").ok())
    };
    newest_delivery(stored("observation"), stored("dispatch"))
}

/// Read one whole row in the snapshot of this check.
// formal: no decision — Ask for the row by its key under the query deadline, and count it.
async fn point(
    collection: &Collection<Document>,
    id: &str,
    reading: &mut TurnReading,
    snapshot: &mut ClientSession,
) -> Result<Option<Document>, ScanError> {
    collection
        .clone_with_type::<RawDocumentBuf>()
        .find_one(doc! {"_id": id})
        .read_concern(ReadConcern::snapshot())
        .session(snapshot)
        .max_time(QUERY_DEADLINE)
        .await?
        .map(|row| reading.take(row))
        .transpose()
}

/// The collections of one observation and the application readers that it needs.
pub struct EvidenceStore<'a, Target> {
    pub agent_commands: &'a Collection<Document>,
    pub agents: &'a Collection<Document>,
    pub sandboxes: &'a Collection<Document>,
    pub agent_log: &'a Collection<Document>,
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub matches_requested_stop:
        fn(&Document, &Agent, &AdmittedAgentCommand, &AgentCommandId) -> bool,
    pub target: fn(AgentId, String, u64) -> Target,
}

impl<Target> EvidenceStore<'_, Target> {
    /// Observe the turn through the caller's snapshot session.
    // formal: core — Follow the snapshot through the matching reading, response, Agent, controls, parent, checkpoint and history, and stop at the first hold. | MongoDB snapshot, BSON and row decoders, Layer 2 StaleTurnSettlement and requested-Stop reader | Read only what the next action needs under the existing deadline. The history reader retains exact progress and translates its own failure. Also decided by stale_turns::rules::same_turn, stale_turns::rules::history_page, stale_turns::rules::progress_quiet, stale_turns::evidence::rules::unconfirmed_turn. | stale_turns::evidence::rules::observe_turn
    pub async fn observe(
        &self,
        candidate: &Candidate,
        now: DateTime,
        reading: &mut TurnReading,
        read_existing_seal: bool,
        snapshot: &mut ClientSession,
    ) -> Result<Observation<Target>, ScanError> {
        // Each step either supplies the next action or ends this observation before another read.
        macro_rules! next {
            ($step:expr => $advance:ident) => {
                let ObserveAction::$advance = next!($step) else {
                    unreachable!("the rule returned an action for another step")
                };
            };
            ($step:expr) => {
                match observe_turn($step) {
                    ObserveAction::InvalidReading => return Err(ScanError::Invalid),
                    ObserveAction::Hold(reason) => return Ok(Observation::Hold(reason)),
                    action => action,
                }
            };
        }

        let turn = TurnKey {
            agent: candidate.agent.as_str(),
            command: candidate.command.as_str(),
            turn: candidate.turn,
        };
        next!(ObserveStep::Reading(reading.is_of(turn)) => ReadCommand);
        let command = point(
            self.agent_commands,
            candidate.command.as_str(),
            reading,
            snapshot,
        )
        .await?;
        next!(ObserveStep::CommandRow(command.is_some()) => DecodeCommand);
        let command = command.expect("the observation rule selected a command row");
        let command = records::read(&command).map_err(|_| ScanError::Invalid)?;
        let envelope = &command.receipt.envelope;
        let response = ResponseEvidence {
            status: command.status,
            command: envelope.command_id.as_str(),
            agent: envelope.agent_id.as_str(),
            is_message: envelope.command.kind() == AgentOperationKind::SendMessage,
            dispatch: command.work.dispatch.as_ref().map(dispatch_identity),
        };
        next!(ObserveStep::Response {
            candidate: candidate.identity(),
            evidence: response
        } => ReadAgent);
        let dispatch = command
            .work
            .dispatch
            .as_ref()
            .expect("the observation rule accepted a dispatch");
        let row = point(self.agents, candidate.agent.as_str(), reading, snapshot).await?;
        next!(ObserveStep::AgentRow(row.is_some()) => DecodeAgent);
        let row = row.expect("the observation rule selected an Agent row");
        let agent = (self.read_agent)(&row)?;
        let conversation = &agent.conversation;
        let working = AgentEvidence {
            response: command.status,
            delivery_allows_probe: StaleTurnSettlement::delivery_allows_probe(
                &agent, &command, dispatch,
            ),
            active_turn: conversation.active_turn,
            generation: conversation.runtime_generation,
            owner_matches: StaleTurnSettlement::owner_matches(&envelope.owner, &agent),
            status: agent.status,
            operation_blocks: conversation.operation.as_ref().is_some_and(|operation| {
                StaleTurnSettlement::operation_blocks(
                    operation,
                    dispatch,
                    candidate.turn,
                    candidate.generation,
                )
            }),
        };
        next!(ObserveStep::Agent {
            turn: candidate.turn,
            generation: candidate.generation,
            evidence: working
        } => CheckStop);
        let stop = |row| ObserveStep::Stop {
            requested: candidate.interrupt.is_some(),
            seal: read_existing_seal,
            row,
        };
        if let (ObserveAction::ReadStop, Some(id)) =
            (next!(stop(StopRow::Unread)), &candidate.interrupt)
        {
            let control = point(self.agent_commands, id.as_str(), reading, snapshot).await?;
            next!(stop(match control {
                Some(control) => StopRow::Read {
                    is_requested_stop: (self.matches_requested_stop)(
                        &control, &agent, &command, id
                    ),
                },
                None => StopRow::Missing,
            }) => ReadControls);
        }
        // An owner's Stop can wait for this send. It has not reached the runtime
        // and must not hold back the question that can end the turn.
        let awaiting_input = StaleTurnSettlement::awaiting_input(&agent, &command);
        let pending_control = self
            .agent_commands
            .find_one(other_controls(
                &candidate.agent,
                candidate.interrupt.as_ref(),
                unconfirmed_turn(read_existing_seal, awaiting_input, Some(candidate.turn)),
            ))
            .projection(doc! {"_id": 0, "found": {"$literal": true}})
            .read_concern(ReadConcern::snapshot())
            .session(&mut *snapshot)
            .max_time(QUERY_DEADLINE)
            .await?;
        next!(ObserveStep::OtherControls {
            found: pending_control.is_some(),
            conversation_present: conversation.conversation_id.is_some(),
        } => ReadParent);
        let conversation_id = conversation
            .conversation_id
            .as_ref()
            .expect("the observation rule accepted a conversation");
        let sandbox = agent.sandbox_id.as_str();
        let parent = point(self.sandboxes, sandbox, reading, snapshot).await?;
        next!(ObserveStep::ParentRow(parent.is_some()) => DecodeParent);
        let parent = parent.expect("the observation rule selected a parent row");
        let parent = (self.read_sandbox)(&parent)?;
        let runtime = parent.runtime.as_ref();
        next!(ObserveStep::Parent(ParentEvidence {
            owner: parent.owner.as_str(),
            agent_owner: agent.owner.as_str(),
            status: parent.status,
            credential_pending: parent.credential.pending.is_some(),
            operation_in_flight: parent.in_flight_operation().is_some(),
            boot_known: runtime.is_some_and(|runtime| runtime.boot_id.is_some()),
        }) => ReadCheckpoint);

        let checkpoint = checkpoint::read(&row)?;
        let retained = checkpoint.as_ref().map(|checkpoint| CheckpointEvidence {
            matches_agent: checkpoint.matches(&agent),
            assembling: !checkpoint.assembly.is_empty(),
            sealed: checkpoint.output.is_some(),
        });
        next!(ObserveStep::Checkpoint {
            retained,
            terminal: read_existing_seal
        } => ReadHistory);
        // Both formats retain the same Agent log rows. These projected fields
        // are diagnostic only and never stand in for the recorder's proof.
        let head = conversation.last_seq;
        let mut page = reading.next_page(None, head);
        while let Some(rows) = page {
            let mut cursor = self
                .agent_log
                .clone_with_type::<RawDocumentBuf>()
                .find(doc! {"agent_id": candidate.agent.as_str(), "seq": {
                    "$gte": rows.first, "$lte": rows.last,
                }})
                .sort(doc! {"seq": 1})
                .hint(Hint::Name("agent_log_sequence".into()))
                .projection(progress::fields())
                .max_time(QUERY_DEADLINE)
                .limit(rows.limit)
                .batch_size(PAGE_ROWS)
                .read_concern(ReadConcern::snapshot())
                .session(&mut *snapshot)
                .await?;
            let mut stream = cursor.stream(&mut *snapshot);
            while let Some(row) = stream.try_next().await? {
                let row = reading.take(row)?;
                reading.observe(&row)?;
            }
            page = reading.next_page(Some(rows.first), head);
        }
        let stop_requested = candidate.interrupt.is_some();
        let ObserveAction::DecideQuiet(age) = next!(ObserveStep::History(reading.finish(
            head,
            clock_seconds(now),
            stop_requested,
        ))) else {
            unreachable!("the observation rule accepted the history")
        };
        let operation = conversation
            .operation
            .as_ref()
            .map(|operation| open_send(operation.state.send_state()));
        let ObserveAction::Quiet { prewrite_only } = next!(ObserveStep::Quiet {
            age,
            stop_requested,
            terminal: read_existing_seal,
            awaiting_input,
            operation,
            retained,
        }) else {
            return Ok(Observation::Progressing);
        };
        Ok(Observation::Quiet {
            target: (self.target)(
                candidate.agent.clone(),
                conversation_id.clone(),
                candidate.generation,
            ),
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
// formal: core — Select every other open control of the Agent, except the stop under investigation and one that waits for the unconfirmed send. | BSON Document | Write the proved statuses and exceptions. A null condition also matches a missing field. | stale_turns::evidence::rules::other_controls_plan
pub fn other_controls(
    agent: &AgentId,
    stop: Option<&AgentCommandId>,
    unconfirmed_turn: Option<u64>,
) -> Document {
    let plan = other_controls_plan(stop.is_some(), unconfirmed_turn);
    let mut query = doc! {
        "agent_id": agent.as_str(),
        "status": {"$in": plan.open.to_vec()},
        "record.receipt.envelope.command.type": {"$ne": plan.except_kind},
    };
    if let Some(id) = stop.filter(|_| plan.except_stop) {
        query.insert("_id", doc! {"$ne": id.as_str()});
    }
    if let Some(stop) = plan.except_waiting {
        let waiting = doc! {
            "record.receipt.envelope.command.type": stop.kind,
            "record.target_turn": stop.turn,
            "record.work.dispatch": Bson::Null,
        };
        query.insert("$nor", vec![waiting]);
    }
    query
}

// formal: core — Read one key only when it can name a stored row. | BSON Document | Measure the text in bytes. | stale_turns::evidence::rules::key_is_usable
fn usable_key<'a>(row: &'a Document, field: &str) -> Option<&'a str> {
    let key = row.get_str(field).ok()?;
    key_is_usable(key.len()).then_some(key)
}

// formal: no decision — Read the server clock in whole seconds and take a time before 1970 as zero.
fn clock_seconds(now: DateTime) -> u64 {
    u64::try_from(now.timestamp_millis().max(0)).unwrap_or(0) / 1000
}

#[cfg(test)]
mod tests {
    use super::{rules::STOP_GRACE_SECONDS, *};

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
