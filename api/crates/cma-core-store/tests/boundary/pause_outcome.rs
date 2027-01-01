use super::image_update_terminal::done;
use super::operation_phase::Unanswered;
use super::retained_revive_readback::revive;
use super::revive_publication::{reopened, unread, unwritten};
use super::sandbox_operation_completion::fenced;
use cma_core_store::sandbox_transactions::pause_outcome::{
    cancellation_events, cancelled_rows, parked_agents, paused_rows, require_paused_agents,
    returned_agent, CancelledPause, PauseOutcomeCalls,
};
use cma_core_store::sandbox_transactions::pause_outcome_rules::wakes_commands;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::segment_response::ReadObservation;
use cma_core_store::work_schema::numbered_phase::operation_phase_filter;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, RollbackCause,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentLogKind, AgentStatus, SandboxEventKind, SandboxStatus};
use layer2_core::{AgentId, SandboxId, SubjectId};
use mongodb::bson::{doc, serialize_to_bson, Document};
use mongodb::{ClientSession, SessionCursor};

const AT: &str = "2027-01-01T00:00:00Z";

fn conflicts<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

fn pause(phase: OpExecPhase) -> OperationContext {
    let mut ctx = revive();
    ctx.lease.op_kind = MajorOpKind::PauseSandbox;
    ctx.lease.phase = phase;
    ctx
}

fn calls() -> PauseOutcomeCalls<Unanswered, u8> {
    PauseOutcomeCalls {
        agents: unread().agents,
        release_commands: |_, _, _, _| unwritten("no command is released"),
        append_event: |_, _, _, _, _| unwritten("no event is written"),
        append_metered: |_, _, _, _, _, _| unwritten("no event is metered"),
        stage_notice: |_, _, _| unwritten("no notice is staged"),
        wake: |_, _| unwritten("nobody is woken"),
    }
}

/// No Agent is read before the Sandbox.
struct NoAgents;

impl ReadObservation for NoAgents {
    async fn next(
        &mut self,
        _: &mut SessionCursor<Document>,
        _: &mut ClientSession,
    ) -> Result<Option<Document>, mongodb::error::Error> {
        unwritten("no Agent was read")
    }

    fn complete(&mut self) {
        unwritten("no Agent was read")
    }
}

async fn finish(ctx: &OperationContext) -> Result<Confirmed<()>, SandboxStoreError> {
    let store = Unanswered::new(None).await;
    store
        .core
        .publish_retained_pause(
            &store,
            (ctx, "receipt"),
            |_| NoAgents,
            |_| unwritten("no Sandbox was read"),
            &calls(),
        )
        .await
}

async fn cancel(
    ctx: &OperationContext,
    proved: &OperationContext,
) -> Result<Confirmed<()>, SandboxStoreError> {
    let store = Unanswered::new(None).await;
    let cancelled = CancelledPause {
        ctx,
        proof: fenced(proved),
        cause: RollbackCause::Deadline,
        at: AT,
    };
    store
        .core
        .publish_retained_pause_cancellation(
            &store,
            cancelled,
            |_| unwritten("no Sandbox was read"),
            &calls(),
        )
        .await
}

#[tokio::test]
async fn a_foreign_operation_ends_no_pause() {
    let executing = pause(OpExecPhase::Executing);
    let fencing = pause(OpExecPhase::FencingRollback);
    let foreign: [fn(&mut OperationContext); 2] = [
        |ctx| ctx.resource = OperationResource::Agent("agent-a".into()),
        |ctx| ctx.lease.op_kind = MajorOpKind::ReviveSandbox,
    ];
    for change in foreign {
        let (mut ended, mut returned) = (executing.clone(), fencing.clone());
        change(&mut ended);
        change(&mut returned);
        assert_eq!(finish(&ended).await, Ok(Confirmed::Superseded));
        assert_eq!(
            cancel(&returned, &returned).await,
            Ok(Confirmed::Superseded)
        );
    }
    // A Pause in its rollback does not finish, and a cancellation needs its own proof.
    assert_eq!(finish(&fencing).await, Ok(Confirmed::Superseded));
    let mut later = fencing.clone();
    later.lease.op_fence += 1;
    assert_eq!(cancel(&fencing, &later).await, Ok(Confirmed::Superseded));
}

#[tokio::test]
async fn an_unanswered_read_ends_no_pause() {
    let ended = finish(&pause(OpExecPhase::Executing)).await;
    assert!(matches!(ended, Err(SandboxStoreError::Unavailable(_))));
    let fencing = pause(OpExecPhase::FencingRollback);
    let cancelled = cancel(&fencing, &fencing).await;
    assert!(matches!(cancelled, Err(SandboxStoreError::Unavailable(_))));
}

#[test]
fn the_rows_of_a_pause_name_its_receipt() {
    let row = |ctx, status: SandboxStatus, phase, held| {
        operation_phase_filter(status.as_str(), ctx, phase, held).unwrap()
    };
    let (ctx, phase) = (pause(OpExecPhase::Executing), OpExecPhase::Executing);
    let rows = paused_rows(&ctx, "receipt").unwrap();
    assert_eq!(rows.held, row(&ctx, SandboxStatus::Pausing, phase, true));
    let mut replay = row(&ctx, SandboxStatus::Paused, phase, false);
    replay.insert("op_pause_receipt_sha256", "receipt");
    assert_eq!(rows.replay, replay);

    let phase = OpExecPhase::FencingRollback;
    let ctx = pause(phase);
    let cancelled = CancelledPause {
        ctx: &ctx,
        proof: fenced(&ctx),
        cause: RollbackCause::Deadline,
        at: AT,
    };
    let rows = cancelled_rows(&cancelled).unwrap();
    let cause = serialize_to_bson(&RollbackCause::Deadline).unwrap();
    let mut held = row(&ctx, SandboxStatus::Pausing, phase, true);
    held.insert("op_rollback_cause", cause.clone());
    assert_eq!(rows.held, held);
    let mut replay = row(&ctx, SandboxStatus::Active, phase, false);
    replay.insert("op_rollback_cause", cause);
    let proof = serialize_to_bson(cancelled.proof.observation()).unwrap();
    replay.insert("op_rollback_proof", proof);
    assert_eq!(rows.replay, replay);
    assert_eq!(
        parked_agents(&ctx),
        doc! {
            "sandbox_id": ctx.resource_id(),
            "status": "paused",
            "op_lease.op_kind": "pause_sandbox",
            "op_lease.op_id": "revive-a",
        }
    );
}

/// An Agent that this Pause parked at generation 7.
fn parked() -> Agent {
    let (mut agent, _) = reopened(AgentStatus::Ready);
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.runtime_generation = Some(7);
    agent
}

#[test]
fn a_cancelled_pause_gives_back_only_its_parked_agents() {
    let agent = parked();
    let change = done(returned_agent(&agent, 7, AT));
    assert_eq!(change.expected_revision, agent.revision);
    assert_eq!(change.agent.status, AgentStatus::Ready);
    assert_eq!(
        change.agent.conversation.last_seq,
        agent.conversation.last_seq + 1
    );
    assert!(matches!(
        change.logs[..],
        [AgentLogKind::StatusChanged {
            from: AgentStatus::Paused,
            to: AgentStatus::Ready,
        }]
    ));
    let changes: [fn(&mut Agent); 3] = [
        |agent| agent.status = AgentStatus::Ready,
        |agent| agent.conversation.runtime_generation = Some(6),
        |agent| agent.conversation.runtime_generation = None,
    ];
    for change in changes {
        let mut other = parked();
        change(&mut other);
        assert!(conflicts(returned_agent(&other, 7, AT)));
    }
    let mut last = parked();
    last.conversation.last_seq = u64::MAX;
    assert!(matches!(
        returned_agent(&last, 7, AT),
        Err(ApplyError::Domain(SandboxStoreError::SequenceConflict))
    ));
}

#[test]
fn the_sandbox_is_reported_before_its_agents() {
    let mut pausing = super::retained_decisions::sandbox();
    pausing.status = SandboxStatus::Pausing;
    let mut active = pausing.clone();
    active.status = SandboxStatus::Active;
    let (first, mut second) = (parked(), parked());
    second.id = AgentId("another".into());
    let events = cancellation_events(&pausing, &active, [&first, &second].into_iter());
    let returned = |agent: &Agent| SandboxEventKind::AgentStatusChanged {
        agent_id: agent.id.clone(),
        from: AgentStatus::Paused,
        to: AgentStatus::Ready,
    };
    assert_eq!(
        events,
        [
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Pausing,
                to: SandboxStatus::Active,
            },
            returned(&first),
            returned(&second),
        ]
    );
}

#[test]
fn a_working_agent_keeps_its_sandbox_from_pausing() {
    let (agent, mut sandbox) = (parked(), super::retained_decisions::sandbox());
    sandbox.id = agent.sandbox_id.clone();
    sandbox.owner = agent.owner.clone();
    let judge = |agent: Agent| require_paused_agents(&sandbox, &[parked(), agent]);
    assert!(judge(agent).is_ok());
    let changes: [fn(&mut Agent); 3] = [
        |agent| agent.sandbox_id = SandboxId("another".into()),
        |agent| agent.owner = SubjectId("another".into()),
        |agent| agent.status = AgentStatus::Ready,
    ];
    for change in changes {
        let mut other = parked();
        change(&mut other);
        assert!(conflicts(judge(other)));
    }
}

#[test]
fn only_a_released_command_wakes_its_worker() {
    assert!(wakes_commands(1));
    assert!(!wakes_commands(0));
}
