use cma_runtime_wire::wire::v4::{Reopened, RestartAgentReceipt, RestartAgentResponse};
use cma_runtime_wire::{AgentSlot, ConversationId};
use cma_sandbox_domain::agent::Agent;
use cma_sandbox_domain::agent_work::{AgentCleanupDebt, AgentWorkState};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::sandbox::store::agent_restart_guard::{
    owner_restart_guard, RestartReceipt, RestartState,
};
use cma_sandbox_domain::sandbox::store::agent_restart_ready::owner_restart_ready;
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::store::agent_control::AgentControlTarget;
use cma_sandbox_domain::store::SandboxStoreError;
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use serde_json::json;

const NOW: &str = "2026-01-02T03:00:00Z";
const LATER: &str = "2026-01-02T03:04:05Z";

/// An Agent whose owner asked for a restart, with a failed attempt, a retry time and open cleanup.
fn restarting() -> (Agent, ActiveOpLease, RestartAgentResponse) {
    let mut agent: Agent = serde_json::from_value(json!({
        "id": "agent", "worktree_id": "worktree", "workspace_id": "workspace", "sandbox_id": "sandbox",
        "owner": "owner", "creation_key": "creation-1", "creation_fingerprint": "a".repeat(64),
        "profile": {
            "id": "profile", "revision": 1, "digest": "c".repeat(64),
            "content": {
                "isolated_agent": false, "model": "model", "thinking_effort": "high",
                "permission_level": "guarded", "skills": [], "system_prompt": ""
            }
        },
        "status": "restarting",
        "conversation": {"last_seq": 9, "conversation_id": "conversation", "runtime_generation": 4},
        "work": AgentWorkState::settled(NOW.into()),
        "created_at": NOW, "updated_at": NOW, "ready_at": NOW, "origin": {"type": "manual"}, "revision": 7
    }))
    .unwrap();
    let kind = MajorOpKind::RestartAgent;
    let lease = ActiveOpLease::successor(None, "op".into(), kind, "worker".into(), 1000).unwrap();
    agent.hydrate_operation_lease(Some(lease.clone()));
    agent.work.attempts = 2;
    agent.work.cleanup_not_before = Some(LATER.into());
    agent
        .work
        .cleanup_debt
        .push(AgentCleanupDebt::open("open".into(), "a".repeat(64)));
    let keys = lease.effect_keys("agent");
    let response = RestartAgentResponse::new(
        lease.op_fence,
        RestartAgentReceipt {
            rt_op_id: keys.supervisor_operation_key("restart_agent").to_string(),
            reopened: Reopened {
                agent_id: AgentSlot::new("agent"),
                conversation_id: ConversationId::new("conversation"),
            },
        },
    );
    (agent, lease, response)
}

#[test]
fn a_confirmed_restart_publishes_the_same_agent_as_ready() {
    let (agent, lease, response) = restarting();
    let ready = owner_restart_ready(&agent, &lease, &response, LATER.into()).unwrap();
    let mut expected = agent.clone();
    expected.status = AgentStatus::Ready;
    expected.revision = 8;
    expected.updated_at = LATER.into();
    expected.ready_at = Some(LATER.into());
    expected.work.ready_at = LATER.into();
    expected.work.attempts = 0;
    expected.work.cleanup_not_before = None;
    expected.work.cleanup_debt.clear();
    expected.hydrate_operation_lease(None);
    assert_eq!(ready, expected);
    assert_eq!(ready.operation_fence(), lease.op_fence);

    let refused = Err(SandboxStoreError::Conflict);
    for at in ["", "invalid", "2026-01-02T02:59:59Z"] {
        assert_eq!(
            owner_restart_ready(&agent, &lease, &response, at.into()),
            refused
        );
    }
    let changes: [fn(&mut Agent, &mut ActiveOpLease, &mut RestartAgentResponse); 7] = [
        |agent, _, _| agent.status = AgentStatus::Starting,
        |agent, _, _| agent.revision = u64::MAX,
        |agent, _, _| agent.conversation.active_turn = Some(2),
        |_, lease, _| lease.lease_until_ms += 1,
        |_, _, response| response.authority_fence += 1,
        |_, _, response| response.receipt.rt_op_id = "other".into(),
        |_, _, response| response.receipt.reopened.agent_id = AgentSlot::new("other"),
    ];
    for change in changes {
        let (mut agent, mut lease, mut response) = restarting();
        change(&mut agent, &mut lease, &mut response);
        assert_eq!(
            owner_restart_ready(&agent, &lease, &response, LATER.into()),
            refused
        );
    }
}

#[test]
fn a_control_request_names_the_agent_it_saw() {
    let (agent, ..) = restarting();
    let target = AgentControlTarget {
        agent_id: AgentId("agent".into()),
        worktree_id: WorktreeId("worktree".into()),
        workspace_id: WorkspaceId("workspace".into()),
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId("owner".into()),
        expected_status: AgentStatus::Restarting,
        expected_revision: 7,
    };
    assert_eq!(AgentControlTarget::from(&agent), target);
}

#[test]
fn restart_checks_exact_custody_and_response() {
    let at = "2026-01-02T03:04:05Z";
    let lease = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::RestartAgent,
        "worker".into(),
        1000,
    )
    .unwrap();
    let mut other = lease.clone();
    other.lease_until_ms += 1;
    assert!(lease.same_retained_custody(&lease));
    assert!(!lease.same_retained_custody(&other));
    let mut stored = serde_json::to_value(&lease).unwrap();
    stored["admitted_fence"] = serde_json::json!(lease.op_fence);
    let explicit_origin: ActiveOpLease = serde_json::from_value(stored).unwrap();
    assert_eq!(
        lease.originating_fence(),
        explicit_origin.originating_fence()
    );
    assert!(!lease.same_retained_custody(&explicit_origin));

    let state = || RestartState {
        status: AgentStatus::Restarting,
        held_lease: Some(&lease),
        fence: lease.op_fence,
        agent_id: "agent",
        conversation_id: Some("retained"),
        runtime_generation: Some(4),
        active_turn: None,
        stop_requested: false,
        updated_at: at,
    };
    let response = || RestartReceipt {
        fence: lease.op_fence,
        effect_key: "effect",
        agent_id: "agent",
        conversation_id: "retained",
    };
    assert!(owner_restart_guard(
        state(),
        &lease,
        response(),
        "effect",
        at
    ));
    assert!(!owner_restart_guard(
        state(),
        &other,
        response(),
        "effect",
        at
    ));
    assert!(!owner_restart_guard(
        state(),
        &lease,
        response(),
        "other",
        at
    ));
    assert!(!owner_restart_guard(
        state(),
        &lease,
        response(),
        "effect",
        "2026-01-02T03:04:04Z"
    ));
    let mut wrong = response();
    wrong.conversation_id = "other";
    assert!(!owner_restart_guard(state(), &lease, wrong, "effect", at));
    let mut absent = state();
    absent.conversation_id = None;
    assert!(!owner_restart_guard(
        absent,
        &lease,
        response(),
        "effect",
        at
    ));
    let mut stale = state();
    stale.stop_requested = true;
    assert!(!owner_restart_guard(
        stale,
        &lease,
        response(),
        "effect",
        at
    ));
    let mut stale = state();
    stale.runtime_generation = Some(0);
    assert!(!owner_restart_guard(
        stale,
        &lease,
        response(),
        "effect",
        at
    ));
}
