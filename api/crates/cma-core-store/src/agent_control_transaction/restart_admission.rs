//! Admit the Restart of a stopped Agent: its caller, its lease, its write, and the answer to a repeated request.
use cma_kit_mongo::{record_bson, signed};
use layer2_core::{
    operation::{valid_idempotency_key, OperationClaim},
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        store::{
            AgentControlStoreError, AgentRestartAcceptance, AgentRestartRequest, SandboxStoreError,
        },
        Agent, AgentLogEntry,
    },
    seconds_from_rfc3339, Capability, SandboxId,
};
use layer3_adapter::wire::v4::{MutationProvenance, RestartAgentRequest, RestartAgentResponse};
use mongodb::{
    bson::{deserialize_from_bson, doc, spec::BinarySubtype, Binary, Bson, Document, Timestamp},
    options::ReadConcern,
    ClientSession,
};
use serde::{de::DeserializeOwned, Serialize};

use super::{restart_plan::retained_stream, ApplyError, CONTROL_UNCLAIMED};
use crate::{
    agent_control_errors::{store_error, unavailable, unknown_control},
    agent_control_lineage::snapshot::{load_control_snapshot, ControlSnapshot, LineageReaders},
    agent_control_receipt::STOP_RECEIPT_FIELD,
    agent_log_segments::{
        log_store::AgentLogs,
        publication::PublicationIdentity,
        read_observation::ReadPort,
        writer_commit::{rules::stored_exactly, AggregateUpdate},
        writer_plan::capacity::AppendCapacity,
    },
    agent_restart_dispatch::{
        relay_predecessor, ACTIVE_RESTART_RELAY_PREDECESSOR, ACTIVE_RESTART_STREAM,
    },
    agent_restart_predecessor::{
        predecessor_fields, qualified_restart_source, ACTIVE_RESTART_FIELD,
    },
    agent_restart_receipt::{self as receipts, RecordedRestart},
    agent_restart_work::{encode_acceptance, receipt_key},
    agent_stop_evidence::{
        rules::required_value, OWNER_STOP_ACKNOWLEDGEMENT, ROLLBACK_STOP_FINALITY,
    },
    agent_stop_runtime,
    agent_worker_transaction::publication_parents::rules::lease_settled,
    conversation_checkpoint_storage::carry_fields,
    guarded::{lifecycle_admission_filter, transition_with_fence_where},
    sandbox_storage::agent_records::agent_replacement_fields,
    work_lease_renewal::rules::renewal_expiry_millis,
    CoreStore,
};

pub mod attempt;
pub mod rules;
use rules::{
    acceptance_answers, later_source, order_kept, proof_of, restart_allowed, restart_capacity,
    runtime_record, schedule_kept, stop_named, woken_sandbox, workspace_full, AskedRestart,
    NamedStop, RepeatedRestart, RuntimeRecord,
};

/// What the last settled Restart left for the relay of the next one.
pub type SettledRestart =
    fn(&Document) -> Result<Option<(MutationProvenance, RestartAgentResponse)>, SandboxStoreError>;

/// What the application knows about its own stored receipts.
#[derive(Clone, Copy)]
pub struct ReceiptReaders {
    pub settled: SettledRestart,
    pub proves: fn(&RestartAgentRequest, RestartAgentResponse) -> bool,
}

/// The lease of the operation that ended, and the one that the Restart gets.
pub struct RestartCustody {
    ended: ActiveOpLease,
    restart: ActiveOpLease,
}

/// The write of an admission, and the proof of the Stop that it names.
pub struct AdmissionWrite {
    pub update: AggregateUpdate,
    pub proof: Document,
}

// formal: no decision — Construct the existing conflict.
fn conflict() -> AgentControlStoreError {
    AgentControlStoreError::Conflict
}

// formal: blocked — Construct the corruption error with its text. | Rust String conversion | The given text is copied. | restart_admission::a_repeated_request_answers_only_for_its_own_agent
fn corrupt(detail: &str) -> AgentControlStoreError {
    AgentControlStoreError::Corrupt(detail.to_owned())
}

/// Encode one record of the write.
// formal: blocked — Encode one record, and report a record that BSON cannot hold as corruption. | Serde and BSON encoder | The text of the encoder is kept. | restart_admission::an_admission_writes_every_record_of_the_restart
fn encoded<T: Serialize>(record: &T) -> Result<Bson, ApplyError> {
    record_bson(record)
        .map_err(|detail| ApplyError::Domain(AgentControlStoreError::Corrupt(detail)))
}

/// Read one record of the row. An unreadable one counts as absent.
// formal: blocked — Decode one stored record or ignore it. | BSON and Serde decoder | An absent and an unreadable record are both none. | restart_admission::a_repeated_request_answers_only_for_its_own_schedule
fn stored<T: DeserializeOwned>(row: &Document, field: &str) -> Option<T> {
    let value = row.get(field)?;
    deserialize_from_bson(value.clone()).ok()
}

/// Accept only the owner, with an own claim on exactly this Restart.
// formal: core — Report every other caller as not found. | Layer 2 authorization, operation claim and key format | The expected operation is formatted with the Agent, and the three library answers are passed on. | agent_control_transaction::restart_admission::rules::restart_allowed
pub fn accept_caller(request: &AgentRestartRequest) -> Result<(), AgentControlStoreError> {
    let (target, caller, claim) = (&request.target, &request.caller, &request.claim);
    let expected = format!("agent:owner-restart:{}", target.agent_id);
    let asks = AskedRestart {
        owner: target.owner.as_str(),
        caller: caller.subject.as_str(),
        claimed_by: claim.subject().as_str(),
        operation: claim.operation(),
        expected: &expected,
    };
    let authorized = caller.authorization.allows(Capability::UseOwnSandboxes);
    let valid_key = valid_idempotency_key(claim.key().as_bytes());
    if restart_allowed(&asks, authorized, valid_key) {
        Ok(())
    } else {
        Err(AgentControlStoreError::NotFound)
    }
}

/// Answer a repeated request with its stored acceptance, and name the Sandbox to wake.
// formal: core — Wake only for an Agent that still restarts. | BSON decoder and Layer 2 identity clone | The acceptance is decoded and checked before its Agent is asked. | agent_control_transaction::restart_admission::rules::woken_sandbox
pub fn replayed(
    claim: &OperationClaim,
    row: &Document,
    current: &ControlSnapshot,
) -> Result<(AgentRestartAcceptance, Option<SandboxId>), AgentControlStoreError> {
    let acceptance = receipts::decode(claim, row)?;
    replay_stands(current, &acceptance)?;
    let agent = &current.agent;
    let wake = woken_sandbox(agent.status, agent.sandbox_id.clone());
    Ok((acceptance, wake))
}

// formal: core — Refuse a stored acceptance that this Agent cannot have got. | BSON and Serde decoder, timestamp decoder | Both records of the running Restart are decoded before they are compared. Also decided by agent_control_transaction::restart_admission::rules::stop_named and agent_control_transaction::restart_admission::rules::schedule_kept. | agent_control_transaction::restart_admission::rules::acceptance_answers
fn replay_stands(
    snapshot: &ControlSnapshot,
    acceptance: &AgentRestartAcceptance,
) -> Result<(), AgentControlStoreError> {
    let (row, agent) = (&snapshot.row, &snapshot.agent);
    let answer = RepeatedRestart {
        agent: acceptance.agent_id.as_str(),
        revision: acceptance.revision,
        timed: seconds_from_rfc3339(&acceptance.accepted_at).is_some(),
        incarnation: acceptance.next_incarnation,
        stop: &acceptance.predecessor_stop_operation,
    };
    if !acceptance_answers(&answer, agent.id.as_str(), agent.revision) {
        return Err(corrupt("restart acceptance does not match the Agent"));
    }
    let Some(source) = &acceptance.source else {
        // This path returns an existing receipt. Workers require a typed source.
        return Ok(());
    };
    let named = NamedStop {
        agent: source.stop.agent_id.as_str(),
        workspace: source.stop.workspace_id.as_str(),
        sandbox: source.stop.runtime.sandbox_id.as_str(),
        operation: &source.stop.operation_id,
    };
    let expected = NamedStop {
        agent: agent.id.as_str(),
        workspace: agent.workspace_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        operation: &acceptance.predecessor_stop_operation,
    };
    if !stop_named(&named, source.stop.originating_fence, &expected) {
        return Err(corrupt("restart source does not match the Agent"));
    }
    let active: Option<AgentRestartAcceptance> = stored(row, ACTIVE_RESTART_FIELD);
    let lease: Option<ActiveOpLease> = stored(row, "op_lease");
    let kept = schedule_kept(
        acceptance.revision,
        agent.revision,
        active.as_ref() == Some(acceptance),
        lease.as_ref(),
        |lease| qualified_restart_source(row, agent, lease, acceptance).is_some(),
    );
    if !kept {
        let detail = "restart acceptance does not match the scheduled work";
        return Err(corrupt(detail));
    }
    Ok(())
}

/// Name the source whose Stop has to be repaired before the admission.
// formal: core — Name only a source that continues a later runtime. | Layer 2 Restart source | The source is borrowed. | agent_control_transaction::restart_admission::rules::later_source
pub fn source_to_repair(
    request: &AgentRestartRequest,
) -> Option<&layer2_core::sandbox::store::AgentRestartSource> {
    let source = request.observed_process.as_ref();
    later_source(
        source,
        source.is_some_and(|source| source.qualified_runtime.is_some()),
    )
}

/// Give the Restart its lease behind the ended operation, and the Agent its next fence.
// formal: core — Refuse a missing lease, an unusable time and an exhausted fence as a conflict. | BSON and Serde decoder, Layer 2 lease and work | Layer 2 builds the successor and raises it to the fences of the work. The fence that the ended operation reserved goes before both. Also decided by agent_control_transaction::rules::reserved_successor and agent_stop_evidence::rules::required_value. | work_lease_renewal::rules::renewal_expiry_millis
pub fn custody(
    row: &Document,
    acceptance: &AgentRestartAcceptance,
    next: &mut Agent,
) -> Result<RestartCustody, ApplyError> {
    let refused = || ApplyError::Domain(conflict());
    let lease = required_value(row.get("op_lease").cloned(), refused())?;
    let ended: ActiveOpLease = deserialize_from_bson(lease)
        .map_err(|error| ApplyError::Domain(corrupt(&error.to_string())))?;
    let admitted = renewal_expiry_millis(seconds_from_rfc3339(&acceptance.accepted_at));
    let admitted = required_value(admitted, refused())?;
    let (operation, holder) = (acceptance.operation_id.clone(), CONTROL_UNCLAIMED.into());
    let kind = MajorOpKind::RestartAgent;
    let restart = ActiveOpLease::successor(Some(&ended), operation, kind, holder, admitted);
    let mut restart = required_value(restart, refused())?;
    let successor = super::successor_fence(row, &ended, restart.op_fence)?;
    restart.op_fence = required_value(next.work.control_fence(successor), refused())?;
    next.work.next_fence = restart.op_fence + 1;
    // Admission reserves the fence. A worker claims its own custody in the
    // routed shard before running any receiver effect.
    restart.lease_until_ms = 0;
    Ok(RestartCustody { ended, restart })
}

/// Keep the order of the last command that was admitted before the Restart.
// formal: core — Refuse an order below the recorded one as corruption. | Layer 2 Agent | The stored order is written unchanged. | agent_control_transaction::restart_admission::rules::order_kept
pub fn keep_command_order(
    current: &Agent,
    stored: Option<u64>,
    next: &mut Agent,
) -> Result<(), ApplyError> {
    if !order_kept(stored, current.work.pre_restart_command_order) {
        let detail = "Agent command order regressed before restart";
        return Err(ApplyError::Domain(corrupt(detail)));
    }
    next.work.pre_restart_command_order = stored;
    Ok(())
}

/// Refuse a Restart in a full Workspace.
// formal: core — Name the limit and the number of live Agents. | Layer 2 control error | Both numbers are passed on. | agent_control_transaction::restart_admission::rules::workspace_full
pub fn require_room(live: u64, limit: u8) -> Result<(), ApplyError> {
    match workspace_full(live, limit) {
        None => Ok(()),
        Some(live) => Err(ApplyError::Domain(AgentControlStoreError::LimitReached {
            limit,
            live,
        })),
    }
}

/// Write one number as BSON keeps it.
// formal: blocked — Store one number, and report one beyond the signed range as corruption that names the field. | BSON integer conversion | The text of the conversion is kept. | restart_admission::an_admission_writes_every_record_of_the_restart
fn number(value: u64, field: &str) -> Result<i64, ApplyError> {
    signed(value, field)
        .map_err(|detail| ApplyError::Domain(AgentControlStoreError::Corrupt(detail)))
}

/// Build the write of the admission on exactly the Agent that was read.
// formal: core — Name the proof of the ended operation, and store or require the record of a later runtime. | BSON encoder and the lent receipt decoder | The parts are built in the order of their refusals: proof, guard, Agent, record of the runtime, predecessor, lease, acceptance, stream, relay and checkpoint. Also decided by agent_control_transaction::restart_admission::rules::runtime_record and agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_admission::rules::proof_of
pub fn admission_write(
    current: &ControlSnapshot,
    custody: &RestartCustody,
    next: &Agent,
    acceptance: &AgentRestartAcceptance,
    repaired: bool,
    readers: &ReceiptReaders,
) -> Result<AdmissionWrite, ApplyError> {
    let (row, agent, ended) = (&current.row, &current.agent, &custody.ended);
    let refused = || ApplyError::Domain(conflict());
    let unproved = || ApplyError::Domain(AgentControlStoreError::RestartEvidenceRequired);
    let unread = |error| ApplyError::Domain(store_error(error));
    let revision = number(agent.revision, "Agent revision")?;
    let sequence = number(agent.conversation.last_seq, "Agent log sequence")?;
    let field = proof_of(
        ended.op_kind,
        OWNER_STOP_ACKNOWLEDGEMENT,
        ROLLBACK_STOP_FINALITY,
    );
    let field = required_value(field, refused())?;
    let proof = required_value(row.get_document(field).ok(), unproved())?;
    let lease = required_value(row.get("op_lease").cloned(), refused())?;
    let mut filter = lifecycle_admission_filter(
        agent.id.as_str(),
        Some(ended.op_fence),
        "stopped",
        doc! {
            "revision": revision,
            "op_lease": lease,
            "last_seq": sequence,
            "record.conversation.last_seq": sequence,
            field: proof,
            ACTIVE_RESTART_FIELD: {"$exists": false},
            "channel_reuse_cleanup_execution": {"$exists": false},
            "channel_history_seal": {"$exists": false},
        },
    )?;
    let mut fields = agent_replacement_fields(next).map_err(unread)?;
    let source = acceptance.source.as_ref();
    let later = source.is_some_and(|source| source.qualified_runtime.is_some());
    let record = || {
        let record = row.get_document(agent_stop_runtime::FIELD).ok();
        required_value(record, unproved())
    };
    match runtime_record(later, repaired) {
        RuntimeRecord::Unneeded => {}
        RuntimeRecord::Stored => {
            fields.insert(agent_stop_runtime::FIELD, record()?);
        }
        RuntimeRecord::Expected => {
            filter.insert(agent_stop_runtime::FIELD, record()?);
        }
    }
    let stopped_at = agent.stopped_at.as_deref();
    let predecessor = predecessor_fields(stopped_at, &current.receipts, acceptance);
    fields.extend(predecessor.map_err(ApplyError::Domain)?);
    fields.insert("op_lease", encoded(&custody.restart)?);
    fields.insert(ACTIVE_RESTART_FIELD, encoded(acceptance)?);
    let stream = retained_stream(row, agent).map_err(unread)?;
    fields.insert(ACTIVE_RESTART_STREAM, encoded(&stream)?);
    let source = required_value(source, unproved())?;
    let relay = relay_predecessor(
        row,
        agent,
        &current.worktree,
        source,
        readers.settled,
        readers.proves,
    );
    let relay = relay.map_err(unread)?;
    fields.insert(ACTIVE_RESTART_RELAY_PREDECESSOR, encoded(&relay)?);
    carry_fields(row, agent, next, &mut fields).map_err(unread)?;
    Ok(AdmissionWrite {
        update: AggregateUpdate { filter, fields },
        proof: doc! {field: proof},
    })
}

/// Name the publication of the admission by its operation and the digest of its request.
// formal: blocked — Name the publication by the accepted operation, the digest of the request and the accepted time. | BSON binary and Rust String clone | Each value is copied unchanged. | restart_admission::a_restart_is_published_under_its_operation
pub fn admission_identity(
    claim: &OperationClaim,
    acceptance: &AgentRestartAcceptance,
) -> PublicationIdentity {
    PublicationIdentity {
        key: acceptance.operation_id.clone(),
        fingerprint: Binary {
            subtype: BinarySubtype::Generic,
            bytes: claim.fingerprint().to_vec(),
        },
        appended_at: acceptance.accepted_at.clone(),
    }
}

/// Choose the room in the log for the entries that end an open first message.
// formal: core — Give the room of a Stop only to an admission with entries. | Layer 2 log entries | Their number is counted. | agent_control_transaction::restart_admission::rules::restart_capacity
pub fn admission_capacity(logs: &[AgentLogEntry]) -> AppendCapacity {
    restart_capacity(logs.len())
}

/// Take the consumed proofs from the Agent and store the acceptance, after all its parents are fenced.
// formal: core — Refuse a Restart whose own write was replaced. | MongoDB driver and BSON encoder | The update names the revision, the operation and the proof of this admission. The acceptance is inserted last. | agent_worker_transaction::publication_parents::rules::lease_settled
pub async fn settle_admission<S: Sync, P: ReadPort>(
    (store, core): (AgentLogs<'_, S, P>, &CoreStore),
    request: &AgentRestartRequest,
    (custody, proof): (&RestartCustody, Document),
    (next, acceptance): (&Agent, &AgentRestartAcceptance),
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let mut predicate = doc! {
        "revision": number(next.revision, "restart revision")?,
        "op_lease.op_id": &custody.restart.op_id,
    };
    predicate.extend(proof);
    let consumed = doc! {"$unset": {
        STOP_RECEIPT_FIELD: "", OWNER_STOP_ACKNOWLEDGEMENT: "", ROLLBACK_STOP_FINALITY: "",
    }};
    let agents = core.agents();
    let fence = custody.restart.op_fence;
    let id = request.target.agent_id.as_str();
    let removed = transition_with_fence_where(
        &agents,
        session,
        id,
        fence,
        "restarting",
        predicate,
        consumed,
    );
    if !lease_settled(removed.await?) {
        return Err(ApplyError::Domain(conflict()));
    }
    let record = encode_acceptance(&request.claim, acceptance).map_err(ApplyError::Domain)?;
    receipts::records(store)
        .insert_one(record)
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    Ok(())
}

/// Look for an admission without an answer in one snapshot at its own time.
// formal: core — Confirm only the proposed acceptance with its publication, and wake only for an Agent that still restarts. | MongoDB driver | The Agent and its parents are read first, then the acceptance, then the publication. Another acceptance keeps the commit unknown. Also decided by agent_stop_evidence::rules::required_value and agent_control_transaction::restart_admission::rules::woken_sandbox. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn read_back<S: Sync, P: ReadPort>(
    (store, core): (AgentLogs<'_, S, P>, &CoreStore),
    readers: LineageReaders,
    request: &AgentRestartRequest,
    proposed: &AgentRestartAcceptance,
    publication: Option<RecordedRestart>,
    at: Timestamp,
) -> Result<(AgentRestartAcceptance, Option<SandboxId>), AgentControlStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .map_err(unavailable)?;
    let current = load_control_snapshot(core, readers, &request.target, &mut session, true).await;
    let current = current.map_err(|error| refusal(error.into()))?;
    let row = receipts::records(store)
        .find_one(doc! {"_id": receipt_key(&request.claim)})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?;
    let absent = || unknown_control("original restart acceptance is absent");
    let row = match row {
        Some(row) => row,
        None => return Err(absent()),
    };
    let (recorded, wake) = replayed(&request.claim, &row, &current)?;
    if !stored_exactly(Some(&recorded), proposed, AgentRestartAcceptance::eq) {
        let detail = "acceptance differs from the original restart proposal";
        return Err(unknown_control(detail));
    }
    if let Some(publication) = publication {
        publication.verify(store, &mut session).await?;
    }
    Ok((recorded, wake))
}

/// Report a refused read to the caller, who has no transaction to repeat.
// formal: blocked — Keep a refusal, and report a driver error as unavailable with its text. | MongoDB driver error | The verifier does not see either error; the test names both. | restart_admission::a_failed_read_back_keeps_its_cause
fn refusal(error: ApplyError) -> AgentControlStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => unavailable(error),
    }
}
