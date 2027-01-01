//! Repair the closure of a Stop whose rollback finality an earlier Revive did not carry.
use cma_kit_mongo::signed;
use futures_util::TryStreamExt;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentRuntimeLineage, AgentStopReceipt, SandboxStoreError, MAX_PAGE_SIZE},
    Agent, RuntimeBinding, Sandbox, SandboxEventKind,
};
use layer3_adapter::{owner_protocol::ReceiverReplacement, wire::v4::RuntimeIdentity};
use mongodb::{
    bson::{self, doc, Document},
    options::ReadConcern,
};
use serde::de::DeserializeOwned;

use super::{
    closed,
    rules::{
        binding_source, closure_current, every_revive_read, repair_needed, revive_step,
        revives_since, BindingSource, ReviveStep,
    },
    start, Closure, FIELD, PAUSE_PROOF,
};
use crate::{
    agent_control_lineage::matches_retained_runtime,
    agent_log_segments::transaction_scope::TransactionScope,
    agent_receiver_pause::{bound, committed_replacement, RevivePauseProof},
    agent_restart_predecessor::{evidence, rules::times_ordered},
    agent_stop_evidence::{
        rules::required_value, OWNER_STOP_ACKNOWLEDGEMENT, ROLLBACK_STOP_FINALITY,
    },
    sandbox_storage::event_records::read_event,
    CoreStore,
};

/// The committed Revive after which a closure is missing.
struct CommittedRevive {
    lease: ActiveOpLease,
    predecessor: ActiveOpLease,
    pause: RevivePauseProof,
    replaced: RuntimeBinding,
    started: RuntimeIdentity,
}

/// Before rollback finality was carried through Revive, a stopped Agent could
/// retain a previous Stop's witness. Repair only a committed same-home Revive.
// formal: core — Repair a closure once, and only for a Stop that a rollback proved and whose runtime is gone. | MongoDB driver, BSON and Serde decoder | The parent is read only for a Stop that needs the repair. An unreadable earlier closure is a conflict. Also decided by agent_stop_runtime::rules::closure_current, agent_stop_runtime::rules::binding_source and agent_stop_evidence::rules::required_value. | agent_stop_runtime::rules::repair_needed
pub async fn restore_rollback_closure(
    core: &CoreStore,
    row: &mut Document,
    agent: &Agent,
    sandbox: &Sandbox,
    stop: &AgentStopReceipt,
    mut scope: Option<&mut TransactionScope<'_>>,
) -> Result<bool, SandboxStoreError> {
    let conflict = || SandboxStoreError::Conflict;
    let slot = closed(agent);
    let needed = repair_needed(
        &slot,
        row.contains_key(ROLLBACK_STOP_FINALITY),
        row.contains_key(OWNER_STOP_ACKNOWLEDGEMENT),
        matches_retained_runtime(sandbox, &stop.runtime),
    );
    if !needed {
        return Ok(false);
    }
    let earlier: Option<Closure> = row
        .get(FIELD)
        .cloned()
        .map(bson::deserialize_from_bson)
        .transpose()
        .map_err(|_| conflict())?;
    let revision = earlier.as_ref().map(|closure| closure.stopped_revision);
    if closure_current(revision, agent.revision) {
        return Ok(false);
    }
    let parent = revived_parent(core, scope.as_deref_mut(), agent, sandbox).await?;
    let revive = committed_revive(&parent, sandbox)?;
    let source = binding_source(
        &slot,
        &evidence(stop),
        &start(&revive.pause.runtime),
        &bound(&revive.replaced),
        revive.predecessor.op_fence,
        earlier.as_ref().map(Closure::stored).as_ref(),
    );
    let binding = match required_value(source, conflict())? {
        BindingSource::Replaced => revive.replaced,
        BindingSource::Earlier => {
            earlier_binding(core, scope, sandbox, stop, revive.replaced).await?
        }
    };
    let conversation = agent.conversation.conversation_id.clone();
    let dispatch: Document = recorded(&parent, "op_revive_dispatch")?;
    let closure = Closure {
        stop: stop.clone(),
        stopped_revision: agent.revision,
        worktree_id: agent.worktree_id.clone(),
        conversation_id: required_value(conversation, conflict())?,
        incarnation: required_value(agent.conversation.runtime_generation, conflict())?,
        runtime: AgentRuntimeLineage {
            sandbox_id: sandbox.id.clone(),
            generation: revive.started.generation,
            boot_id: revive.started.boot_id,
            home_identity: revive.started.home_identity,
        },
        stop_binding: binding,
        pause: revive.pause,
        revive_operation_id: revive.lease.op_id,
        revive_fence: revive.lease.op_fence,
        dispatch_sha256: text(&dispatch, "payload_sha256")?,
        receipt_sha256: text(&parent, "op_revive_receipt_sha256")?,
    };
    let closure = bson::serialize_to_document(&closure)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    row.insert(FIELD, closure);
    Ok(true)
}

/// The Sandbox at exactly this revision, with the records of its last Revive.
// formal: core — Refuse a Sandbox that is no longer active at this revision. | MongoDB driver | Within a transaction the row is read by its session, and otherwise from a majority. A failed read is unavailable. | agent_stop_evidence::rules::required_value
async fn revived_parent(
    core: &CoreStore,
    scope: Option<&mut TransactionScope<'_>>,
    agent: &Agent,
    sandbox: &Sandbox,
) -> Result<Document, SandboxStoreError> {
    let revision =
        signed(sandbox.revision, "Sandbox revision").map_err(SandboxStoreError::Corrupt)?;
    let filter = doc! {
        "_id": agent.sandbox_id.as_str(),
        "owner": agent.owner.as_str(),
        "status": "active",
        "revision": revision,
    };
    let projection = doc! {
        "op_lease": 1,
        "op_committed_phase": 1,
        "op_terminal_result": 1,
        "op_revive_receiver_predecessor": 1,
        "op_revive_dispatch": 1,
        "op_revive_receipt_sha256": 1,
        "op_revive_predecessor_operation": 1,
        (PAUSE_PROOF): 1,
    };
    let sandboxes = core.sandboxes();
    let parent = match scope {
        Some(scope) => scope.find_projected(&sandboxes, filter, projection).await,
        None => {
            sandboxes
                .find_one(filter)
                .projection(projection)
                .read_concern(ReadConcern::majority())
                .await
        }
    }
    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    required_value(parent, SandboxStoreError::Conflict)
}

// formal: core — Read one record of the Revive. | BSON and Serde decoder | A missing record and an unreadable one are both a conflict. | agent_stop_evidence::rules::required_value
fn recorded<T: DeserializeOwned>(parent: &Document, key: &str) -> Result<T, SandboxStoreError> {
    let stored = parent.get_document(key).ok().cloned();
    let stored = stored.and_then(|stored| bson::deserialize_from_document(stored).ok());
    required_value(stored, SandboxStoreError::Conflict)
}

// formal: core — Read one stored text. | BSON document lookup | A missing text is a conflict. | agent_stop_evidence::rules::required_value
fn text(row: &Document, key: &str) -> Result<String, SandboxStoreError> {
    let stored = row.get_str(key).ok().map(str::to_owned);
    required_value(stored, SandboxStoreError::Conflict)
}

/// The Revive that the Sandbox committed after its own Pause.
// formal: core — Accept only a Revive whose kept Pause holds the preceding lease and stopped the replaced binding. | BSON and Serde decoder | An image update is no Revive. Also decided by agent_receiver_pause::rules::replacement_kind and agent_stop_evidence::rules::required_value. | agent_receiver_pause::rules::pause_ended
fn committed_revive(
    parent: &Document,
    sandbox: &Sandbox,
) -> Result<CommittedRevive, SandboxStoreError> {
    let lease: ActiveOpLease = recorded(parent, "op_lease")?;
    let predecessor: ActiveOpLease = recorded(parent, "op_revive_predecessor_operation")?;
    let pause: RevivePauseProof = recorded(parent, PAUSE_PROOF)?;
    let replacement = committed_replacement(parent, sandbox, &lease);
    let (replaced, replacement) = required_value(replacement, SandboxStoreError::Conflict)?;
    let ReceiverReplacement::Revive(started) = replacement else {
        return Err(SandboxStoreError::Conflict);
    };
    if !pause.ended(&predecessor, &replaced) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(CommittedRevive {
        lease,
        predecessor,
        pause,
        replaced,
        started,
    })
}

/// A successful Revive publishes its runtime binding and Revived event at
/// the same instant. Recover the original relay scope only through a chain
/// of Revives, never across an image change, restore or recovery.
// formal: core — Name the binding of the Stop by the first Revive after its start, and only when the Stop ended later. | MongoDB driver and timestamp decoder | The number of Revives bounds the read. Also decided by agent_restart_predecessor::rules::times_ordered and agent_stop_evidence::rules::required_value. | agent_stop_runtime::rules::revives_since
async fn earlier_binding(
    core: &CoreStore,
    scope: Option<&mut TransactionScope<'_>>,
    sandbox: &Sandbox,
    stop: &AgentStopReceipt,
    mut binding: RuntimeBinding,
) -> Result<RuntimeBinding, SandboxStoreError> {
    let conflict = || SandboxStoreError::Conflict;
    let present = required_value(sandbox.runtime.as_ref(), conflict())?;
    let (replaced, stopped) = (binding.provision_generation, stop.runtime.generation);
    let count = required_value(revives_since(replaced, stopped, MAX_PAGE_SIZE), conflict())?;
    let rows = latest_starts(core, scope, sandbox, count).await?;
    if !every_revive_read(rows.len(), count) {
        return Err(conflict());
    }
    let first = first_revive(&rows, &present.bound_at, &binding.bound_at)?;
    let started = layer2_core::seconds_from_rfc3339(&first);
    if !times_ordered(started, evidence(stop).completed_at) {
        return Err(conflict());
    }
    binding.bound_at = first;
    binding.provision_generation = Some(stopped);
    binding.boot_id = Some(stop.runtime.boot_id.clone());
    Ok(binding)
}

// formal: blocked — Read the latest events that end a start of the runtime. | MongoDB driver | The latest come first, and no more than the named number are read. A failed read is unavailable. | stop_runtime::a_repair_follows_the_revives_back_to_the_stop
async fn latest_starts(
    core: &CoreStore,
    scope: Option<&mut TransactionScope<'_>>,
    sandbox: &Sandbox,
    count: u32,
) -> Result<Vec<Document>, SandboxStoreError> {
    let filter = doc! {
        "sandbox_id": sandbox.id.as_str(),
        "record.kind.type": {"$in": [
            "revived", "rotated", "home_restored", "runtime_recovery_admitted",
            "runtime_recovery_quiesced", "failed"
        ]},
    };
    let sort = doc! {"seq": -1};
    let events = core.sandbox_events();
    let rows = match scope {
        Some(scope) => scope.find_page(&events, filter, sort, count).await,
        None => {
            async {
                let page = events.find(filter).sort(sort).limit(i64::from(count));
                let page = page.read_concern(ReadConcern::majority()).await?;
                page.try_collect().await
            }
            .await
        }
    };
    rows.map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
}

/// The time of the earliest of these events, the latest first.
// formal: core — Refuse the first event that is no Revive or that names another binding, and take the time of the last one. | BSON and Serde decoder | Each event is decoded and judged before the next. A page without events is a conflict. | agent_stop_runtime::rules::revive_step
fn first_revive(
    rows: &[Document],
    present: &str,
    replaced: &str,
) -> Result<String, SandboxStoreError> {
    for (index, row) in rows.iter().enumerate() {
        let event = read_event(row)?;
        let revived = matches!(event.kind, SandboxEventKind::Revived);
        let place = (index, rows.len());
        match revive_step(place, revived, &event.appended_at, present, replaced) {
            ReviveStep::Refuse => return Err(SandboxStoreError::Conflict),
            ReviveStep::Continue => {}
            ReviveStep::UseThisTime => return Ok(event.appended_at),
        }
    }
    Err(SandboxStoreError::Conflict)
}
