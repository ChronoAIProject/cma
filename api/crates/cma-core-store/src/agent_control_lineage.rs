//! Settled Delete evidence and the lineage that one Agent control reads.
use cma_kit_mongo::signed;
use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::sandbox::{
    store::{AgentControlStoreError, AgentControlTarget, AgentRuntimeLineage},
    Agent, Sandbox, Workspace, Worktree,
};
use layer3_adapter::wire::v4::PurgeAgentSlotResponse;
use mongodb::bson::{deserialize_from_document, Document};

use crate::{
    agent_control_receipt::rules::ControlSubject,
    delete_publication::finality_record::stored_delete_finality_shape,
    restart_ready_custody::{
        retained_runtime_home_matches, retained_runtime_matches, RetainedRuntime,
    },
};

pub mod fence;
pub mod rules;
pub mod snapshot;
use rules::{
    both_proved, delete_proved, deleted_row, no_effect_kept, parents_match, purge_proved,
    running_stop, startup_authority, target_refusal, DeleteOperation, EffectJournal, ParentRows,
    PurgeReply, SettledOperation, StartupAuthority, StartupReservation, StoredSubject,
    TargetRefusal, WorktreeRow,
};

/// Fields that an Agent keeps from the first dispatched effect on.
const WITNESSES: [&str; 6] = [
    "startup_open_payload",
    "startup_open_provenance",
    "startup_ready_receipt",
    "startup_purge_reservation",
    "startup_failure_receipt",
    "owner_stop_acknowledgement",
];
pub const EFFECT_WITNESSES: &[&str] = &WITNESSES;

// formal: blocked — Read the exact retained effect markers and array lengths. | MongoDB BSON | effect_journal_is_empty consumes these unchanged observations. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::paused_removal_tests::c2_workspace_paused_delete_cascades_without_runtime
pub fn journal_observations(row: &Document, agent: &Agent) -> ([bool; 10], [Option<usize>; 2]) {
    let [open_payload, open_provenance, ready, purge, failure, stop_ack] =
        WITNESSES.map(|field| row.contains_key(field));
    let markers = [
        agent.work.original_open.is_some(),
        !agent.work.worktree_recoveries.is_empty(),
        agent.work.cleanup_not_before.is_some(),
        agent.work.pre_restart_command_order.is_some(),
        open_payload,
        open_provenance,
        ready,
        purge,
        failure,
        stop_ack,
    ];
    let work = row
        .get_document("record")
        .and_then(|record| record.get_document("work"))
        .ok();
    let arrays = ["receipts", "cleanup_debt"].map(|field| {
        work.and_then(|work| work.get_array(field).ok())
            .map(Vec::len)
    });
    (markers, arrays)
}

// formal: core — Report a work record without any retained effect. | Layer 2 Agent and BSON getters | Borrow the retained evidence, count both stored lists and ask the row for each witness. | agent_control_lineage::rules::no_effect_kept
pub fn empty_effect_journal(row: &Document, agent: &Agent) -> bool {
    let work = row
        .get_document("record")
        .and_then(|record| record.get_document("work"))
        .ok();
    let length = |field| {
        let list = work.and_then(|work| work.get_array(field).ok());
        list.map(Vec::len)
    };
    let journal = EffectJournal {
        original_open: agent.work.original_open.as_ref(),
        recoveries: agent.work.worktree_recoveries.len(),
        cleanup_not_before: agent.work.cleanup_not_before.as_deref(),
        restart_order: agent.work.pre_restart_command_order,
        receipts: length("receipts"),
        debts: length("cleanup_debt"),
    };
    no_effect_kept(&journal, EFFECT_WITNESSES, |field| row.contains_key(field))
}

/// Only the explicit lifecycle reservation and empty persisted journal prove
/// absence. A borrowed runtime, missing binding, or unacknowledged Open does not.
// formal: core — Report an Agent that never opened a runtime. | Layer 2 Agent | Layer 2 checks the Agent's own fields before the stored journal. | agent_control_lineage::rules::both_proved
pub fn no_open_record(row: &Document, agent: &Agent) -> bool {
    both_proved(agent.has_no_runtime_effects(), || {
        empty_effect_journal(row, agent)
    })
}

/// Validate standalone Delete finality from the same snapshot as the Agent.
// formal: core — Report a settled Delete from the row of its Agent. | BSON getters and timestamp decoder | Read each compared column in its stored type. The operation is read only from a deleted row of this Agent. Also decided by agent_control_lineage::rules::deleted_row. | agent_control_lineage::rules::both_proved
pub fn has_settled_agent_delete(row: &Document, agent: &Agent) -> bool {
    let deleted = agent.deleted_at.as_deref();
    let seconds = deleted.and_then(layer2_core::seconds_from_rfc3339);
    let deleted = deleted_row(agent.status, seconds, &stored_subject(row), &subject(agent));
    both_proved(deleted, || delete_settled(row, agent))
}

// formal: core — Report the settled operation of a deleted row together with its finality. | BSON getters and Serde decoder | An unreadable operation, settlement or proof refuses. The form of the proof is read only after the operation matches. | agent_control_lineage::rules::delete_proved
fn delete_settled(row: &Document, agent: &Agent) -> bool {
    let lease = row.get_document("op_lease").cloned().ok();
    let Some(lease) =
        lease.and_then(|lease| deserialize_from_document::<ActiveOpLease>(lease).ok())
    else {
        return false;
    };
    let (Ok(settled), Ok(proof)) = (
        row.get_document("agent_settled_operation"),
        row.get_document("agent_delete_finality"),
    ) else {
        return false;
    };
    let operation = DeleteOperation {
        lease: lease.observe(),
        settled: settled_operation(settled),
        revision: row.get_i64("revision").ok(),
    };
    delete_proved(
        &operation,
        agent.revision,
        || stored_delete_finality_shape(proof),
        || no_open_record(row, agent),
        || runtime_purged(proof, &lease, agent),
    )
}

// formal: core — Compare the reply of the runtime with the settled Delete. | Serde decoder and Kit effect keys | Decode the stored reply and derive the original effect key. | agent_control_lineage::rules::purge_proved
fn runtime_purged(proof: &Document, lease: &ActiveOpLease, agent: &Agent) -> bool {
    let reply = deserialize_from_document::<PurgeAgentSlotResponse>(proof.clone()).ok();
    let reply = reply.as_ref().map(|reply| PurgeReply {
        fence: reply.authority_fence,
        slot: reply.receipt.slot.as_str(),
        operation: &reply.receipt.rt_op_id,
    });
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("purge_agent_slot");
    purge_proved(
        reply.as_ref(),
        lease.op_fence,
        agent.id.as_str(),
        key.as_str(),
    )
}

/// Recover the receiver's higher fence after a failed startup cleared its operation.
// formal: core — Select the fence that a failed startup handed on. | BSON getters and Kit integer conversion | Read each field in its stored type; an unrepresentable fence keeps the conversion text. | agent_control_lineage::rules::startup_authority
pub fn settled_startup_authority(
    row: &Document,
    previous_fence: u64,
) -> Result<Option<u64>, AgentControlStoreError> {
    let receipt = row.get_document("startup_failure_receipt").ok();
    let reservation = receipt.and_then(|receipt| receipt.get_document("reservation").ok());
    let reservation = reservation.map(|stored| StartupReservation {
        write_fence: stored.get_i64("write_fence").ok(),
        operation: stored.get_str("operation_id").ok(),
        authority: stored.get_i64("authority_fence").ok(),
    });
    let settled = row.get_document("agent_settled_operation").ok();
    let settled = settled.map(settled_operation);
    match startup_authority(reservation.as_ref(), previous_fence, settled.as_ref()) {
        StartupAuthority::Absent => Ok(None),
        StartupAuthority::Held(fence) => Ok(Some(fence)),
        StartupAuthority::Conflict => Err(AgentControlStoreError::Conflict),
        StartupAuthority::OutOfRange => signed(previous_fence, "settled startup fence")
            .map(|_| None)
            .map_err(AgentControlStoreError::Corrupt),
    }
}

// formal: core — Refuse a control whose target is not this Agent. | Layer 2 Agent and control target | Borrow both lineages and return the error of the selected refusal. | agent_control_lineage::rules::target_refusal
pub fn check_target(
    agent: &Agent,
    target: &AgentControlTarget,
) -> Result<(), AgentControlStoreError> {
    let expected = crate::agent_control_receipt::subject(target);
    let counters = (agent.revision, agent.work.next_fence);
    match target_refusal(&subject(agent), counters, &expected) {
        None => Ok(()),
        Some(refusal) => Err(refusal.into()),
    }
}

impl From<TargetRefusal> for AgentControlStoreError {
    // formal: blocked — Give each refusal of a control target its fixed error. | Layer 2 control error | The verifier does not see the error; the test names all four. | control_lineage::a_control_is_refused_for_its_first_difference
    fn from(refusal: TargetRefusal) -> Self {
        match refusal {
            TargetRefusal::Identity => corrupt("agent storage identity does not match its key"),
            TargetRefusal::Owner => Self::NotFound,
            TargetRefusal::Counters => corrupt("agent revision or work fence is invalid"),
            TargetRefusal::Lineage => Self::Conflict,
        }
    }
}

// formal: core — Refuse parents that do not belong to this Agent. | Layer 2 aggregates | Borrow the identity, the owner and the parents of each row. | agent_control_lineage::rules::parents_match
pub fn check_parents(
    agent: &Agent,
    worktree: &Worktree,
    workspace: &Workspace,
    sandbox: &Sandbox,
) -> Result<(), AgentControlStoreError> {
    let parents = ParentRows {
        worktree: WorktreeRow {
            id: worktree.id.as_str(),
            agent: worktree.agent_id.as_ref().map(|id| id.as_str()),
            workspace: worktree.workspace_id.as_str(),
            sandbox: worktree.sandbox_id.as_str(),
            owner: worktree.owner.as_str(),
        },
        workspace: (
            workspace.id.as_str(),
            workspace.sandbox_id.as_str(),
            workspace.owner.as_str(),
        ),
        sandbox: (sandbox.id.as_str(), sandbox.owner.as_str()),
    };
    if parents_match(&subject(agent), &parents) {
        Ok(())
    } else {
        Err(corrupt("agent lineage does not match its parents"))
    }
}

/// Report whether the Sandbox still runs the runtime that a control recorded.
// formal: core — Match the recorded runtime with the present one, and form the Home identity only after it. | Layer 2 Sandbox and attachment codec | An attachment without an identity does not match. Also decided by restart_ready_custody::retained_runtime_home_matches. | restart_ready_custody::retained_runtime_matches
pub fn matches_retained_runtime(sandbox: &Sandbox, retained: &AgentRuntimeLineage) -> bool {
    let binding = sandbox.runtime.as_ref();
    retained_runtime_matches(
        RetainedRuntime {
            sandbox: retained.sandbox_id.as_str(),
            generation: retained.generation,
            boot: &retained.boot_id,
        },
        sandbox.id.as_str(),
        binding.and_then(|binding| binding.provision_generation),
        binding.and_then(|binding| binding.boot_id.as_deref()),
        || {
            retained_runtime_home_matches(
                &retained.home_identity,
                sandbox
                    .lifecycle
                    .home
                    .as_ref()
                    .and_then(|home| home.attachment())
                    .and_then(|home| home.identity().ok())
                    .as_deref(),
            )
        },
    )
}

// formal: core — Report whether the Agent holds this Stop. | Layer 2 Agent | Observe its present operation. | agent_control_lineage::rules::running_stop
pub fn runs_stop(agent: &Agent, operation_id: &str) -> bool {
    let lease = agent.operation_lease().map(|lease| lease.observe());
    running_stop(lease.as_ref(), operation_id)
}

// formal: blocked — Borrow the lineage of one Agent. | Layer 2 Agent | Each text is borrowed unchanged. | control_lineage::a_control_is_refused_for_its_first_difference
pub(crate) fn subject(agent: &Agent) -> ControlSubject<'_> {
    ControlSubject {
        agent: agent.id.as_str(),
        worktree: agent.worktree_id.as_str(),
        workspace: agent.workspace_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        owner: agent.owner.as_str(),
    }
}

// formal: blocked — Read the lineage columns of one row. | BSON getters | A field of another type is absent. | control_lineage::a_settled_delete_needs_every_column_of_its_agent
fn stored_subject(row: &Document) -> StoredSubject<'_> {
    StoredSubject {
        agent: row.get_str("_id").ok(),
        worktree: row.get_str("worktree_id").ok(),
        workspace: row.get_str("workspace_id").ok(),
        sandbox: row.get_str("sandbox_id").ok(),
        owner: row.get_str("owner").ok(),
    }
}

// formal: blocked — Read the stored record of a settled operation. | BSON getters | A field of another type is absent. | control_lineage::a_settled_delete_needs_its_exact_operation
fn settled_operation(settled: &Document) -> SettledOperation<'_> {
    SettledOperation {
        operation: settled.get_str("operation_id").ok(),
        fence: settled.get_i64("op_fence").ok(),
        generation: settled.get_i64("observation_generation").ok(),
    }
}

// formal: blocked — Construct the corruption error with its text. | Rust String conversion | The given text is copied. | control_lineage::a_control_is_refused_for_its_first_difference
fn corrupt(detail: &str) -> AgentControlStoreError {
    AgentControlStoreError::Corrupt(detail.into())
}
