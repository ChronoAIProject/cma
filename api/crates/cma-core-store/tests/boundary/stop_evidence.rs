//! The proof that an Agent has stopped, with real rows, leases and replies.
use cma_core_store::agent_stop_evidence::{
    matches_stop_effect, read_owner_stop_acknowledgement, read_rollback_stop_evidence,
    read_stop_evidence, OwnerStopAcknowledgement, OWNER_STOP_ACKNOWLEDGEMENT,
    RESTART_ROLLBACK_STOP, ROLLBACK_STOP_FINALITY,
};
use cma_kit_mongo::record_bson;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::SandboxStoreError,
    Agent, AgentStatus, AgentStopReason,
};
use layer3_adapter::{
    wire::{
        v4::{MutationProvenance, RuntimeIdentity, StopAgentReceipt, StopAgentResponse},
        FencedReceipt,
    },
    AgentSlot,
};
use mongodb::bson::{doc, Bson, Document};
use serde::{Deserialize, Serialize};

pub(super) const COMPLETED: &str = "2026-09-05T00:00:45Z";

/// A stored receipt as the runtime owner keeps it: a Stop with its reply, or another control.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Receipt {
    Stop {
        provenance: MutationProvenance,
        response: StopAgentResponse,
    },
    Restart {},
}

pub(super) fn parts(receipt: &Receipt) -> Option<(&MutationProvenance, &StopAgentResponse)> {
    match receipt {
        Receipt::Stop {
            provenance,
            response,
        } => Some((provenance, response)),
        Receipt::Restart {} => None,
    }
}

pub(super) fn reply(agent: &Agent, origin: u64, authority: u64, effect: &str) -> Receipt {
    Receipt::Stop {
        provenance: MutationProvenance {
            originating_fence: origin,
            runtime: RuntimeIdentity {
                sandbox_id: agent.sandbox_id.to_string(),
                generation: 4,
                boot_id: "retained-boot".into(),
                home_identity: "retained-home".into(),
            },
            workspace_id: Some(agent.workspace_id.to_string()),
        },
        response: FencedReceipt::new(
            authority,
            StopAgentReceipt {
                rt_op_id: effect.to_owned(),
                slot: AgentSlot::new(agent.id.as_str()),
                live_processes: 0,
            },
        ),
    }
}

/// An Agent whose owner asked for a Stop, the running operation and the reply of the runtime.
fn stopping() -> (Agent, ActiveOpLease, Receipt) {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Stopping;
    agent.requested_stop_reason = Some(AgentStopReason::Owner);
    agent.conversation.conversation_id = Some("kept-conversation".into());
    let mut lease = ActiveOpLease::successor(
        None,
        "owner-stop".into(),
        MajorOpKind::StopAgent,
        "member".into(),
        1_000,
    )
    .unwrap();
    lease.phase = OpExecPhase::Executing;
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("stop_agent")
        .to_string();
    let receipt = reply(&agent, lease.originating_fence(), lease.op_fence, &effect);
    (agent, lease, receipt)
}

fn conflict<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Conflict))
}

fn corrupt<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Corrupt(_)))
}

#[test]
fn an_owner_stop_is_read_back_from_its_own_reply() {
    let (mut agent, lease, receipt) = stopping();
    let build = |agent: &Agent, lease: &ActiveOpLease, receipt: &Receipt, at: &str| {
        OwnerStopAcknowledgement::from_effect(agent, lease, receipt, parts, at.to_owned())
    };
    let kept = build(&agent, &lease, &receipt, COMPLETED).unwrap();
    assert_eq!(kept.stop.operation_id, lease.op_id);
    assert_eq!(kept.stop.originating_fence, lease.originating_fence());
    assert_eq!(kept.stop.runtime.generation, 4);
    assert_eq!(kept.stop.runtime.boot_id, "retained-boot");
    assert_eq!(kept.stop.runtime.home_identity, "retained-home");
    assert_eq!(kept.stop.completed_at, COMPLETED);
    assert_eq!(kept.conversation_id, "kept-conversation");

    // Every other reply, operation or end is refused.
    assert!(conflict(build(
        &agent,
        &lease,
        &Receipt::Restart {},
        COMPLETED
    )));
    assert!(conflict(build(&agent, &lease, &receipt, "soon")));
    let mut other = lease.clone();
    other.op_kind = MajorOpKind::RestartAgent;
    assert!(conflict(build(&agent, &other, &receipt, COMPLETED)));
    let mut other = lease.clone();
    other.phase = OpExecPhase::FencingRollback;
    assert!(conflict(build(&agent, &other, &receipt, COMPLETED)));
    let mut silent = agent.clone();
    silent.conversation.conversation_id = Some("  ".into());
    assert!(conflict(build(&silent, &lease, &receipt, COMPLETED)));
    let changes: [fn(&mut MutationProvenance, &mut StopAgentResponse); 8] = [
        |provenance, _| provenance.originating_fence += 1,
        |provenance, _| provenance.workspace_id = None,
        |provenance, _| provenance.runtime.sandbox_id.push('x'),
        |provenance, _| provenance.runtime.generation = 0,
        |provenance, _| provenance.runtime.boot_id.clear(),
        |_, response| response.authority_fence += 1,
        |_, response| response.receipt.rt_op_id.push('x'),
        |_, response| response.receipt.live_processes = 1,
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut changed = receipt.clone();
        let Receipt::Stop {
            provenance,
            response,
        } = &mut changed
        else {
            panic!("the fixture is a Stop");
        };
        change(provenance, response);
        // The runtime evidence is no part of the effect itself.
        let evidence_only = matches!(index, 3 | 4);
        assert_eq!(
            matches_stop_effect(&agent, &lease, provenance, response),
            evidence_only,
            "{index}"
        );
        assert!(
            conflict(build(&agent, &lease, &changed, COMPLETED)),
            "{index}"
        );
    }

    let mut row = kept.settlement_fields().unwrap();
    assert!(conflict(read_owner_stop_acknowledgement(
        &row, &agent, parts
    )));
    row.insert("op_lease", record_bson(&lease).unwrap());
    let read = read_owner_stop_acknowledgement(&row, &agent, parts).unwrap();
    assert_eq!(read, Some(kept.clone()));
    agent.status = AgentStatus::Stopped;
    agent.requested_stop_reason = None;
    agent.stop_reason = Some(AgentStopReason::Owner);
    agent.stopped_at = Some(COMPLETED.into());
    assert!(read_owner_stop_acknowledgement(&row, &agent, parts)
        .unwrap()
        .is_some());
    let changes: [fn(&mut Agent); 4] = [
        |agent| agent.stopped_at = Some("2026-09-05T00:00:46Z".into()),
        |agent| agent.stop_reason = Some(AgentStopReason::Operator),
        |agent| agent.worktree_id.0.push('x'),
        |agent| agent.conversation.conversation_id = Some("another".into()),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut other = agent.clone();
        change(&mut other);
        assert!(
            conflict(read_owner_stop_acknowledgement(&row, &other, parts)),
            "{index}"
        );
    }
    row.insert("op_lease", "malformed");
    assert!(corrupt(read_owner_stop_acknowledgement(
        &row, &agent, parts
    )));
    row.insert(OWNER_STOP_ACKNOWLEDGEMENT, "malformed");
    assert!(corrupt(read_owner_stop_acknowledgement(
        &row, &agent, parts
    )));
    let none = read_owner_stop_acknowledgement::<Receipt>(&doc! {}, &agent, parts);
    assert_eq!(none.unwrap(), None);
}

/// A stopped Agent with the acknowledged Stop of its owner.
pub(super) fn acknowledged() -> (Agent, ActiveOpLease, Document) {
    let (mut agent, lease, receipt) = stopping();
    let time = COMPLETED.to_owned();
    let kept = OwnerStopAcknowledgement::from_effect(&agent, &lease, &receipt, parts, time);
    let mut row = kept.unwrap().settlement_fields().unwrap();
    row.insert("op_lease", record_bson(&lease).unwrap());
    agent.status = AgentStatus::Stopped;
    agent.requested_stop_reason = None;
    agent.stop_reason = Some(AgentStopReason::Owner);
    agent.stopped_at = Some(COMPLETED.into());
    (agent, lease, row)
}

/// A stopped Agent whose unfinished Restart was stopped again at the next fence.
pub(super) fn rolled_back() -> (Agent, ActiveOpLease, Document) {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Stopped;
    agent.requested_stop_reason = None;
    agent.stop_reason = Some(AgentStopReason::Owner);
    agent.stopped_at = Some(COMPLETED.into());
    agent.conversation.conversation_id = Some("kept-conversation".into());
    agent.revision = 9;
    let mut lease = ActiveOpLease::successor(
        None,
        "first-restart".into(),
        MajorOpKind::RestartAgent,
        "first-member".into(),
        1_000,
    )
    .unwrap()
    .take_over("rollback-member".into(), 2_000_000)
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    let write = i64::try_from(lease.op_fence).unwrap();
    lease.op_fence += 1;
    agent.hydrate_operation_fence(lease.op_fence);
    let origin = lease.originating_fence();
    let action = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key(RESTART_ROLLBACK_STOP)
        .to_string();
    let receipt = reply(&agent, origin, lease.op_fence, &action);
    let row = doc! {
        "op_lease": record_bson(&lease).unwrap(),
        "agent_settled_operation": {
            "operation_id": &lease.op_id, "op_fence": write + 1, "observation_generation": 9_i64,
        },
        (ROLLBACK_STOP_FINALITY): {
            "reservation": {
                "operation_id": &lease.op_id, "originating_fence": i64::try_from(origin).unwrap(),
                "write_fence": write, "authority_fence": write + 1, "action_key": &action,
            },
            "receipt": record_bson(&receipt).unwrap(),
            "conversation_id": "kept-conversation", "completed_at": COMPLETED,
        },
    };
    (agent, lease, row)
}

#[test]
fn a_stopped_restart_proves_its_stop_once() {
    let (agent, lease, row) = rolled_back();
    let read =
        |row: &Document, agent: &Agent| read_rollback_stop_evidence::<Receipt>(row, agent, parts);
    let (stop, receipt) = read(&row, &agent).unwrap().unwrap();
    assert!(parts(&receipt).is_some());
    assert_eq!(stop.operation_id, lease.op_id);
    assert_eq!(stop.originating_fence, lease.originating_fence());
    assert_eq!(stop.completed_at, COMPLETED);
    assert_eq!(stop.runtime.generation, 4);
    assert_eq!(stop.runtime.sandbox_id, agent.sandbox_id);
    assert_eq!(read(&doc! {}, &agent).unwrap(), None);

    let nested = |row: &mut Document, path: &[&str], value: Bson| {
        let (last, parents) = path.split_last().unwrap();
        let mut at = row;
        for field in parents {
            at = at.get_document_mut(field).unwrap();
        }
        at.insert(*last, value);
    };
    let changes: [(&[&str], Bson); 9] = [
        (&["agent_settled_operation", "op_fence"], Bson::Int64(1)),
        (
            &["agent_settled_operation", "observation_generation"],
            Bson::Int64(0),
        ),
        (
            &["agent_settled_operation", "observation_generation"],
            Bson::Int64(10),
        ),
        (&["agent_settled_operation", "operation_id"], "other".into()),
        (
            &[ROLLBACK_STOP_FINALITY, "reservation", "write_fence"],
            Bson::Int64(0),
        ),
        (
            &[ROLLBACK_STOP_FINALITY, "reservation", "action_key"],
            "other".into(),
        ),
        (
            &[ROLLBACK_STOP_FINALITY, "reservation", "operation_id"],
            "other".into(),
        ),
        (
            &[ROLLBACK_STOP_FINALITY, "completed_at"],
            "2026-09-05T00:00:46Z".into(),
        ),
        (
            &[ROLLBACK_STOP_FINALITY, "conversation_id"],
            "another".into(),
        ),
    ];
    for (path, value) in changes {
        let mut other = row.clone();
        nested(&mut other, path, value);
        assert!(conflict(read(&other, &agent)), "{path:?}");
    }
    let changes: [fn(&mut Agent); 6] = [
        |agent| agent.status = AgentStatus::Failed,
        |agent| agent.stop_reason = Some(AgentStopReason::Failed),
        |agent| agent.requested_stop_reason = Some(AgentStopReason::Owner),
        |agent| agent.hydrate_operation_fence(100),
        |agent| agent.stopped_at = None,
        |agent| agent.conversation.conversation_id = None,
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut other = agent.clone();
        change(&mut other);
        assert!(conflict(read(&row, &other)), "{index}");
    }
    for field in ["op_lease", "agent_settled_operation"] {
        let mut other = row.clone();
        other.remove(field);
        assert!(conflict(read(&other, &agent)), "{field}");
        other.insert(field, "malformed");
        assert!(corrupt(read(&other, &agent)), "{field}");
    }
    let mut other = row;
    other.insert(ROLLBACK_STOP_FINALITY, "malformed");
    assert!(corrupt(read(&other, &agent)));
}

#[test]
fn an_acknowledgement_hides_the_stopped_restart() {
    let (agent, _, mut row) = rolled_back();
    let read = |row: &Document| read_stop_evidence::<Receipt>(row, &agent, parts);
    let rolled = read(&row).unwrap().unwrap();
    assert_eq!(rolled.conversation_id, "kept-conversation");
    assert_eq!(rolled.worktree_id, agent.worktree_id);
    assert_eq!(rolled.stop.operation_id, "first-restart");
    // A stored acknowledgement is read alone, even when it proves nothing.
    row.insert(OWNER_STOP_ACKNOWLEDGEMENT, record_bson(&rolled).unwrap());
    assert!(conflict(read(&row)));
    row.insert(OWNER_STOP_ACKNOWLEDGEMENT, Bson::Null);
    assert!(corrupt(read(&row)));
    assert_eq!(read(&doc! {}).unwrap(), None);
}
