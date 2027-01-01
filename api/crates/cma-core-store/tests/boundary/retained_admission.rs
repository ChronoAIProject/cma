use super::image_update_permits::{conflicts, corrupt, original, sandbox};
use super::operation_phase::Unanswered;
use super::played_server::{self, refused, sent};
use super::retained_revive_readback::unreachable_session;
use super::revive_publication::unwritten;
use super::sandbox_operation_completion::update;
use cma_core_store::agent_log_segments::transaction_scope::TransactionScope;
use cma_core_store::sandbox_transactions::retained_admission::{
    interrupted_turn, numeric_matches, paused_change, pausing_sandbox, prepare_parked_agent,
    require_quiet_agents, reviving_sandbox, stage_pausing_sandbox, updated_change,
    updating_sandbox, AdmissionSteps, PauseAdmissionCalls, RetainedPause, RetainedPauseCause,
    SameImageRevive, RETAINED_OPERATION_RESET_FIELDS,
};
use cma_core_store::sandbox_transactions::retained_admission_rules::*;
use cma_core_store::sandbox_transactions::retained_agents::RetainedAgentCalls;
use cma_core_store::sandbox_transactions::revive_publication::admission::ReviveAdmissionCalls;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::work_schema::envelope::rules::StoredGeneration;
use cma_sandbox_domain::OpExecPhase::Executing;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationFailure, AgentOperationIntent,
    AgentOperationRecord, AgentStatus, FirstMessageDelivery, FirstMessageRecord, Sandbox,
    SandboxReviveCause, SandboxStatus,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Bson, Document};

const AT: &str = "2026-11-01T00:00:00Z";

#[test]
fn retained_fields_keep_their_names_and_integer_widths() {
    assert_eq!(
        RETAINED_OPERATION_RESET_FIELDS,
        [
            "op_retry_at_ms",
            "op_rollback_cause",
            "op_committed_phase",
            "op_revive_trigger_command_id",
            "op_revive_dispatch",
            "op_revive_receipt_sha256",
            "op_revive_receiver_predecessor",
            "op_revive_rollback_sha256",
            "op_revive_rollback_suspend_permit",
            "op_runtime_transition_permit",
            "op_pause_receipt_sha256",
        ]
    );
    assert!(numeric_matches(&Bson::Int32(-1), -1));
    assert!(numeric_matches(&Bson::Int64(i64::MAX), i64::MAX));
    assert!(!numeric_matches(&Bson::Int32(1), 2));
    assert!(!numeric_matches(&Bson::Int64(1), 2));
    assert!(!numeric_matches(&Bson::Double(1.0), 1));
    assert!(!numeric_matches(&Bson::String("1".into()), 1));
    assert!(!numeric_matches(&Bson::Null, 0));
}

fn agent() -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.runtime_generation = Some(1);
    agent.conversation.last_seq = 1;
    agent
}

fn unresolved() -> AgentOperationRecord {
    let payload_sha256 = "a".repeat(64);
    let intent = AgentOperationIntent::SendMessage { payload_sha256 };
    AgentOperationRecord::new(1, 1, 1, intent, AT.into()).unwrap()
}

fn parked_from(from: AgentStatus) -> AgentLogKind {
    AgentLogKind::StatusChanged {
        from,
        to: AgentStatus::Paused,
    }
}

#[test]
fn parking_forgets_a_write_the_outgoing_runtime_cannot_report() {
    for ambiguous in [false, true] {
        let mut agent = agent();
        let mut operation = unresolved();
        if ambiguous {
            let failure =
                AgentOperationFailure::new("input_write_ambiguous", "the link closed", AT).unwrap();
            operation.require_recovery(failure).unwrap();
        }
        agent.conversation.operation = Some(operation);

        let parked = prepare_parked_agent(&agent, AT).unwrap();

        assert_eq!(
            parked.agent.conversation.operation, None,
            "a parked Agent must not keep a write that blocks dispatch"
        );
        assert_eq!(parked.logs, vec![parked_from(AgentStatus::Ready)]);
        assert_eq!(
            parked.agent.conversation.last_seq,
            agent.conversation.last_seq + 1
        );
    }
}

#[test]
fn parking_leaves_a_settled_write_as_it_is() {
    let mut agent = agent();
    let mut operation = unresolved();
    operation.mark_write_confirmed(AT.into()).unwrap();
    agent.conversation.operation = Some(operation.clone());

    let parked = prepare_parked_agent(&agent, AT).unwrap();

    assert_eq!(parked.agent.conversation.operation, Some(operation));
    assert_eq!(parked.logs, vec![parked_from(AgentStatus::Ready)]);
}

#[test]
fn parking_fails_a_first_message_the_outgoing_runtime_cannot_complete() {
    // Inside its turn, and left open by an earlier park that closed only the turn.
    for in_turn in [true, false] {
        let mut agent = agent();
        let mut first = FirstMessageRecord::new("origin", "do the task", AT).unwrap();
        first.fence_dispatch(1, 1, AT.into()).unwrap();
        first.mark_execution_observed(AT.into()).unwrap();
        agent.conversation.first_message = Some(first);
        if in_turn {
            agent.status = AgentStatus::Working;
            agent.conversation.active_turn = Some(1);
        }

        let parked = prepare_parked_agent(&agent, AT).unwrap();

        let first = parked.agent.conversation.first_message.as_ref().unwrap();
        assert_eq!(
            first.state,
            FirstMessageDelivery::Failed,
            "a parked Agent must not keep a first message that blocks later messages"
        );
        let failed = AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::Failed,
            recovery_generation: 0,
        };
        let expected = if in_turn {
            let interrupted = AgentLogKind::TurnInterrupted { turn_sequence: 1 };
            vec![interrupted, failed, parked_from(AgentStatus::Working)]
        } else {
            vec![failed, parked_from(AgentStatus::Ready)]
        };
        assert_eq!(parked.logs, expected);
        assert_eq!(parked.agent.conversation.active_turn, None);

        // Only the interrupted turn gives a cutoff. A failed first message alone ends no turn.
        let cutoff = interrupted_turn(&agent, &parked.logs, AT).unwrap();
        let interrupted = in_turn.then(|| AgentLogEntry {
            agent_id: agent.id.clone(),
            seq: agent.conversation.last_seq + 1,
            appended_at: AT.into(),
            kind: AgentLogKind::TurnInterrupted { turn_sequence: 1 },
        });
        assert_eq!(cutoff, interrupted);
    }
}

#[test]
fn parking_keeps_a_first_message_that_was_never_attempted() {
    let mut agent = agent();
    let queued = FirstMessageRecord::new("origin", "do the task", AT).unwrap();
    agent.conversation.first_message = Some(queued.clone());

    let parked = prepare_parked_agent(&agent, AT).unwrap();

    assert_eq!(parked.agent.conversation.first_message, Some(queued));
    assert_eq!(parked.logs, vec![parked_from(AgentStatus::Ready)]);
}

fn lease(kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(None, "operation".into(), kind, "member".into(), 1_000).unwrap()
}

/// An active Sandbox on its sixth generation, with its native Home.
fn active() -> Sandbox {
    let mut sandbox = sandbox(&update(Executing));
    sandbox.status = SandboxStatus::Active;
    sandbox.runtime = Some(original());
    sandbox.lifecycle.suspended_runtime = None;
    sandbox.lifecycle.home_recovery = None;
    sandbox.credential.delivered = false;
    sandbox.hydrate_operation_lease(None);
    sandbox
}

fn paused() -> Sandbox {
    let mut sandbox = sandbox(&update(Executing));
    sandbox.status = SandboxStatus::Paused;
    sandbox.credential.delivered = false;
    sandbox.hydrate_operation_lease(None);
    sandbox
}

fn pause(cause: RetainedPauseCause<'_, ()>) -> RetainedPause<'_, ()> {
    RetainedPause {
        operation_id: "operation",
        owner_member: "member",
        owner_epoch: 3,
        at: AT,
        cause,
        notice: None,
    }
}

fn pausing(
    expected: &Sandbox,
    row: &Document,
    cause: RetainedPauseCause<'_, ()>,
) -> Result<(Sandbox, Document), ApplyError> {
    let lease = lease(MajorOpKind::PauseSandbox);
    pausing_sandbox(expected, row, pause(cause), &lease, |_, _, epoch| {
        Ok(doc! {"op_owner_epoch": epoch as i64})
    })
}

#[test]
fn a_row_of_another_generation_admits_no_pause() {
    let active = active();
    for row in [
        doc! {},
        doc! {"runtime_generation": Bson::Null},
        doc! {"runtime_generation": 6},
        doc! {"runtime_generation": 6_i64},
    ] {
        let (next, fields) = pausing(&active, &row, RetainedPauseCause::Manual).unwrap();
        assert_eq!(next.status, SandboxStatus::Pausing);
        assert_eq!(fields.get_i64("runtime_generation").unwrap(), 6);
        assert_eq!(fields.get_str("op_pause_cause").unwrap(), "manual");
        assert_eq!(fields.get("op_pause_eligible_at"), Some(&Bson::Null));
        let target = fields.get_document("op_quiescence_target").unwrap();
        assert_eq!(target.get_str("kind").unwrap(), "retained_runtime");
    }
    for stored in [
        Bson::Int32(5),
        Bson::Int64(7),
        Bson::Double(6.0),
        "6".into(),
    ] {
        let row = doc! {"runtime_generation": stored};
        assert!(conflicts(pausing(
            &active,
            &row,
            RetainedPauseCause::Manual
        )));
    }
    let mut unnumbered = active.clone();
    unnumbered.runtime.as_mut().unwrap().provision_generation = Some(0);
    assert!(conflicts(pausing(
        &unnumbered,
        &doc! {},
        RetainedPauseCause::Manual
    )));
    let mut unnamed = active.clone();
    unnamed.runtime.as_mut().unwrap().runtime_version.clear();
    assert!(conflicts(pausing(
        &unnamed,
        &doc! {"runtime_generation": 6},
        RetainedPauseCause::Manual
    )));
}

#[test]
fn an_inactive_sandbox_is_paused_only_after_its_time() {
    let active = active();
    let inactivity = |eligible_at| {
        let cause = RetainedPauseCause::Inactivity { eligible_at };
        pausing(&active, &doc! {}, cause)
    };
    let (_, fields) = inactivity(AT).unwrap();
    assert_eq!(fields.get_str("op_pause_cause").unwrap(), "inactivity");
    assert_eq!(fields.get_str("op_pause_eligible_at").unwrap(), AT);
    assert!(conflicts(inactivity("2026-11-01T00:00:01Z")));
    assert!(conflicts(inactivity("unread")));
}

pub(super) fn pause_calls() -> PauseAdmissionCalls<Unanswered, u8, ()> {
    PauseAdmissionCalls {
        steps: AdmissionSteps {
            validate: |_, _, _| unwritten("no Sandbox was read"),
            successor: |_, _, _| unwritten("no operation is numbered"),
        },
        agents: agent_calls(),
        read_workspace: |_| unwritten("no Workspace was read"),
        operation_fields: |_, _, _| unwritten("no operation is written"),
        stage: |_, _, _| unwritten("no operation is written"),
        hold_credit: |_, _, _, _, _| unwritten("no payer is judged"),
        settle_turn: |_, _, _| unwritten("no turn is settled"),
    }
}

fn agent_calls() -> RetainedAgentCalls<Unanswered, u8> {
    RetainedAgentCalls {
        read_agent: |_| unwritten("no Agent was read"),
        publish: |_, _, _| unwritten("no Agent is written"),
        read_log: |_, _, _| unwritten("no log was read"),
        append: |_, _, _, _| unwritten("no log is written"),
    }
}

#[tokio::test]
async fn a_refused_pause_writes_nothing() {
    let store = Unanswered::new(None).await;
    let (_, _, mut session) = unreachable_session().await;
    let (stopped, row) = (paused(), doc! {});
    let lease = lease(MajorOpKind::PauseSandbox);
    let request = pause(RetainedPauseCause::SpendStop);
    let parent = (&stopped, &row);
    let calls = pause_calls();
    let answer = stage_pausing_sandbox(&store, &mut session, parent, request, &lease, &calls).await;
    assert!(conflicts(answer));
}

#[tokio::test]
async fn an_unanswered_read_admits_nothing() {
    let store = Unanswered::new(None).await;
    let (active, calls) = (active(), pause_calls());
    let (client, server) = played_server::start().await;
    let core = cma_core_store::CoreStore::new(client.database(played_server::DATABASE));
    server.lock().unwrap().find("sandboxes", refused());
    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let request = pause(RetainedPauseCause::CreditStop(()));
    let admitted = core
        .admit_retained_pause(&store, scope, &active, request, None, &calls)
        .await;
    assert!(matches!(admitted, Err(ApplyError::Driver(_))));
    assert_eq!(sent(&server), ["aggregate", "find sandboxes"]);
    session.abort_transaction().await.unwrap();
    assert_eq!(sent(&server), ["abortTransaction"]);

    server.lock().unwrap().find("bridge_allocations", refused());
    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let (row, lease) = (doc! {}, lease(MajorOpKind::PauseSandbox));
    let request = pause(RetainedPauseCause::Manual);
    let staged = core
        .stage_pause_cohort(&store, scope, (&active, &row), request, &lease, &calls)
        .await;
    assert!(matches!(staged, Err(ApplyError::Driver(_))));
    assert_eq!(sent(&server), ["aggregate", "find bridge_allocations"]);
    session.abort_transaction().await.unwrap();
    assert_eq!(sent(&server), ["abortTransaction"]);
}

#[tokio::test]
async fn another_operation_parks_no_agent() {
    let store = Unanswered::new(None).await;
    let calls = agent_calls();
    let (client, server) = played_server::start().await;
    let core = cma_core_store::CoreStore::new(client.database(played_server::DATABASE));
    for (kind, reads) in [
        (MajorOpKind::PauseSandbox, false),
        (MajorOpKind::UpdateSandboxImage, true),
    ] {
        let mut session = client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        assert_eq!(sent(&server), ["aggregate"]);
        if reads {
            server.lock().unwrap().find("sandboxes", refused());
        }
        let (sandbox, lease) = (active(), lease(kind));
        let read = |_: &Document| unwritten("no Sandbox was read");
        let parked = core
            .park_idle_update_agents(&store, scope, &sandbox, (&lease, AT), read, &calls)
            .await;
        if reads {
            assert!(matches!(parked, Err(ApplyError::Driver(_))));
            assert_eq!(sent(&server), ["find sandboxes"]);
        } else {
            assert!(conflicts(parked));
            assert!(sent(&server).is_empty());
        }
        session.abort_transaction().await.unwrap();
        assert_eq!(sent(&server), ["abortTransaction"]);
    }
}

#[test]
fn an_update_parks_the_agents_of_its_own_row() {
    let (sandbox, lease) = (active(), lease(MajorOpKind::UpdateSandboxImage));
    assert_eq!(
        updating_sandbox(&sandbox, &lease).unwrap(),
        doc! {
            "_id": sandbox.id.as_str(), "owner": sandbox.owner.as_str(),
            "op_lease.op_id": "operation", "op_lease.op_fence": 1_i64,
            "op_lease.op_kind": "update_sandbox_image", "op_lease.phase": "executing",
        }
    );
}

pub(super) fn revive_calls() -> ReviveAdmissionCalls<Unanswered, ()> {
    ReviveAdmissionCalls {
        read_agent: |_| unwritten("no Agent was read"),
        read_row: |_, _, _| {
            Box::pin(async { Err(ApplyError::Domain(SandboxStoreError::Conflict)) })
        },
        operation_fields: |_, _, _| unwritten("no operation is written"),
        pause_proof: |_, _, _| unwritten("no proof is read"),
        immutable_image: |_| unwritten("no image is judged"),
        stage: |_, _, _| unwritten("no operation is written"),
    }
}

fn request(target: Option<&str>) -> SameImageRevive<'_> {
    SameImageRevive {
        operation_id: "operation",
        owner_member: "member",
        owner_epoch: 3,
        cause: SandboxReviveCause::AgentMessage,
        at: AT,
        pending_followup_update: target,
    }
}

#[tokio::test]
async fn a_refused_revive_numbers_no_operation() {
    let store = Unanswered::new(None).await;
    let (_, _, mut session) = unreachable_session().await;
    let (paused, calls) = (paused(), revive_calls());
    let steps = pause_calls().steps;
    let admitted = store
        .core
        .admit_same_image_revive(
            &store,
            &mut session,
            &paused,
            request(None),
            None,
            (&calls, &steps),
        )
        .await;
    assert!(conflicts(admitted));

    let (row, lease) = (doc! {}, lease(MajorOpKind::ReviveSandbox));
    let staged = store
        .core
        .stage_same_image_revive(
            &store,
            &mut session,
            (&paused, &row),
            request(Some("next")),
            &lease,
            &calls,
        )
        .await;
    assert!(conflicts(staged));
}

#[tokio::test]
async fn a_refused_row_stages_no_command_revive() {
    let store = Unanswered::new(None).await;
    let (_, _, mut session) = unreachable_session().await;
    let (paused, calls) = (paused(), revive_calls());
    let steps = AdmissionSteps {
        validate: |_, _, _| Err(ApplyError::Domain(SandboxStoreError::NotFound)),
        successor: |_, _, _| unwritten("no operation is numbered"),
    };
    let epoch = |_: &Document| unwritten("no epoch is read");
    let row = doc! {};
    let staged = store
        .core
        .stage_command_revive(
            &store,
            &mut session,
            (&paused, &row),
            (&paused, epoch),
            (&calls, &steps),
        )
        .await;
    assert!(matches!(
        staged,
        Err(ApplyError::Domain(SandboxStoreError::NotFound))
    ));
}

#[test]
fn a_revive_takes_the_next_unused_generation() {
    let (paused, lease) = (paused(), lease(MajorOpKind::ReviveSandbox));
    let revived = |row: Document| reviving_sandbox(&paused, &row, &request(None), &lease);
    for (row, generation) in [
        (doc! {}, 7),
        (doc! {"runtime_generation": Bson::Null}, 7),
        (doc! {"runtime_generation": 5}, 7),
        (doc! {"runtime_generation": 9_i64}, 10),
    ] {
        let next = revived(row).unwrap();
        assert_eq!(next.status, SandboxStatus::Reviving);
        assert_eq!(next.lifecycle.runtime_generation_high_water, generation);
    }
    for (stored, text) in [
        (Bson::Int32(-1), "negative Sandbox runtime generation"),
        (Bson::Int64(-1), "negative Sandbox runtime generation"),
        (Bson::Double(7.0), "invalid Sandbox runtime generation"),
    ] {
        let refused = corrupt(revived(doc! {"runtime_generation": stored}));
        assert_eq!(refused.as_deref(), Some(text));
    }
}

fn working(turn: u64) -> Agent {
    let mut agent = agent();
    agent.status = AgentStatus::Working;
    agent.conversation.active_turn = Some(turn);
    agent
}

#[test]
fn the_first_interruption_ends_the_turn() {
    use ParkedEntry::{Other, TurnInterrupted};
    for (entries, first) in [
        (vec![], None),
        (vec![Other, Other], None),
        (vec![TurnInterrupted, Other], Some(0)),
        (vec![Other, Other, TurnInterrupted], Some(2)),
        (vec![Other, TurnInterrupted, TurnInterrupted], Some(1)),
        (
            vec![Other, TurnInterrupted, TurnInterrupted, Other],
            Some(1),
        ),
    ] {
        assert_eq!(interruption_position(&entries), first);
    }
}

#[test]
fn the_cutoff_keeps_the_sequence_of_its_entry() {
    let previous = working(1);
    let parked = prepare_parked_agent(&previous, AT).unwrap();
    let cutoff = interrupted_turn(&previous, &parked.logs, AT).unwrap();
    let cutoff = cutoff.unwrap();
    assert_eq!(cutoff.seq, previous.conversation.last_seq + 1);
    assert_eq!(
        cutoff.kind,
        AgentLogKind::TurnInterrupted { turn_sequence: 1 }
    );
    let later = [parked_from(AgentStatus::Working), cutoff.kind];
    let moved = interrupted_turn(&previous, &later, AT).unwrap().unwrap();
    assert_eq!(moved.seq, previous.conversation.last_seq + 2);

    let idle = agent();
    let parked = prepare_parked_agent(&idle, AT).unwrap();
    assert!(interrupted_turn(&idle, &parked.logs, AT).unwrap().is_none());
    let mut full = previous;
    full.conversation.last_seq = u64::MAX;
    assert!(matches!(
        interrupted_turn(&full, &later, AT),
        Err(ApplyError::Domain(SandboxStoreError::SequenceConflict))
    ));
}

/// The Sandbox and its owner as the Agent names them.
fn parent(agent: &Agent) -> Sandbox {
    let mut parent = active();
    parent.id = agent.sandbox_id.clone();
    parent.owner = agent.owner.clone();
    parent
}

#[test]
fn a_pause_parks_only_its_own_agents() {
    let own = agent();
    let sandbox = parent(&own);
    assert!(paused_change(&sandbox, &own, AT).unwrap().is_some());
    for status in [AgentStatus::Starting, AgentStatus::Paused] {
        let mut kept = own.clone();
        kept.status = status;
        assert!(paused_change(&sandbox, &kept, AT).unwrap().is_none());
        kept.conversation.active_turn = Some(1);
        assert!(conflicts(paused_change(&sandbox, &kept, AT)));
    }
    let lineage = Some("Pause Agent lineage differs from the parent".to_owned());
    let mut foreign = own.clone();
    foreign.sandbox_id = SandboxId("another".into());
    assert_eq!(corrupt(paused_change(&sandbox, &foreign, AT)), lineage);
    let mut stranger = own;
    stranger.owner = SubjectId("another".into());
    assert_eq!(corrupt(paused_change(&sandbox, &stranger, AT)), lineage);
}

#[test]
fn an_update_parks_an_idle_agent() {
    let idle = agent();
    let sandbox = parent(&idle);
    let change = updated_change(&sandbox, &idle, AT).unwrap();
    assert_eq!(change.agent.status, AgentStatus::Paused);
    assert!(conflicts(updated_change(&sandbox, &working(1), AT)));
}

#[test]
fn only_a_waiting_pause_asks_for_quiet_agents() {
    let mut paused = agent();
    paused.status = AgentStatus::Paused;
    let agents = [agent(), working(1), paused];
    for reason in [
        PauseReason::Manual,
        PauseReason::PrepaidFunding,
        PauseReason::CreditStop,
    ] {
        require_quiet_agents(reason, &agents).unwrap();
    }
    for reason in [PauseReason::Inactivity, PauseReason::SpendStop] {
        assert!(conflicts(require_quiet_agents(reason, &agents)));
        assert!(conflicts(require_quiet_agents(
            reason,
            &[working(1), agent()]
        )));
        require_quiet_agents(reason, &[]).unwrap();
        require_quiet_agents(reason, &agents[..1]).unwrap();
        require_quiet_agents(reason, &[agent(), agent()]).unwrap();
    }
}

const QUIET: AgentActivity<u64, u8> = AgentActivity {
    active_turn: None,
    settled: true,
    stop_reason: None,
    queued: 0,
};
const OPEN: [AgentActivity<u64, u8>; 4] = [
    AgentActivity {
        active_turn: Some(1),
        ..QUIET
    },
    AgentActivity {
        settled: false,
        ..QUIET
    },
    AgentActivity {
        stop_reason: Some(1),
        ..QUIET
    },
    AgentActivity { queued: 1, ..QUIET },
];

#[test]
fn only_an_automatic_pause_waits() {
    assert!(pause_waits_for_quiet(PauseReason::Inactivity));
    assert!(pause_waits_for_quiet(PauseReason::SpendStop));
    assert!(!pause_waits_for_quiet(PauseReason::Manual));
    assert!(!pause_waits_for_quiet(PauseReason::PrepaidFunding));
    assert!(!pause_waits_for_quiet(PauseReason::CreditStop));
}

#[test]
fn each_open_duty_ends_the_quiet() {
    assert!(agent_is_quiet(&QUIET));
    assert!(OPEN.iter().all(|open| !agent_is_quiet(open)));
}

#[test]
fn a_waiting_pause_accepts_only_quiet_agents() {
    for status in [AgentStatus::Ready, AgentStatus::Paused] {
        assert!(pause_accepts_agent(status, &QUIET));
        assert!(!pause_accepts_agent(status, &OPEN[0]));
    }
    assert!(!pause_accepts_agent(AgentStatus::Starting, &QUIET));
}

#[test]
fn a_starting_agent_keeps_its_own_admission() {
    let none = None::<u64>;
    assert_eq!(
        parking_step(AgentStatus::Working, Some(1), none),
        ParkingStep::Park
    );
    for status in [AgentStatus::Starting, AgentStatus::Paused] {
        assert_eq!(parking_step(status, none, none), ParkingStep::Keep);
        assert_eq!(parking_step(status, Some(1), none), ParkingStep::Refuse);
        assert_eq!(parking_step(status, none, Some(1)), ParkingStep::Refuse);
    }
}

#[test]
fn an_update_parks_only_its_own_ready_agents() {
    let (own, none, ready) = (("sandbox", "owner"), None::<u64>, AgentStatus::Ready);
    assert!(update_parks_agent(own, own, ready, &QUIET, none));
    for other in [("other", "owner"), ("sandbox", "other")] {
        assert!(!update_parks_agent(other, own, ready, &QUIET, none));
    }
    assert!(!update_parks_agent(
        own,
        own,
        AgentStatus::Paused,
        &QUIET,
        none
    ));
    assert!(!update_parks_agent(own, own, ready, &OPEN[1], none));
    assert!(!update_parks_agent(own, own, ready, &QUIET, Some(1)));
}

#[test]
fn a_stored_generation_names_the_running_runtime() {
    assert!(pause_runtime_agrees("image", StoredGeneration::Absent, 7));
    assert!(pause_runtime_agrees("image", StoredGeneration::Null, 7));
    assert!(pause_runtime_agrees(
        "image",
        StoredGeneration::Integer(7),
        7
    ));
    assert!(!pause_runtime_agrees(
        "image",
        StoredGeneration::Integer(6),
        7
    ));
    assert!(!pause_runtime_agrees("image", StoredGeneration::Other, 7));
}

#[test]
fn a_damaged_generation_is_named() {
    for (stored, saved) in [
        (StoredGeneration::Absent, SavedGeneration::Used(0)),
        (StoredGeneration::Null, SavedGeneration::Used(0)),
        (StoredGeneration::Integer(0), SavedGeneration::Used(0)),
        (StoredGeneration::Integer(7), SavedGeneration::Used(7)),
        (StoredGeneration::Integer(-1), SavedGeneration::Negative),
        (StoredGeneration::Other, SavedGeneration::Invalid),
    ] {
        assert_eq!(saved_generation(stored), saved);
    }
}

#[test]
fn only_a_requested_revive_takes_an_update() {
    assert!(revive_takes_followup(None, "image", false));
    assert!(revive_takes_followup(Some("next"), "image", true));
    assert!(!revive_takes_followup(Some("next"), "image", false));
    assert!(!revive_takes_followup(Some("image"), "image", true));
}

#[test]
fn only_a_provisioned_runtime_is_paused() {
    assert_eq!(pausable_generation(Some(1)), Some(1));
    assert_eq!(pausable_generation(Some(0)), None);
    assert_eq!(pausable_generation(None), None);
}

#[test]
fn the_next_generation_follows_both_records() {
    assert_eq!(following_generation(7, 3), Some(8));
    assert_eq!(following_generation(3, 7), Some(8));
    assert_eq!(following_generation(0, u64::MAX), None);
}

#[test]
fn a_number_never_wraps() {
    assert_eq!(number_after(7, 0), Some(7));
    assert_eq!(number_after(7, 3), Some(10));
    assert_eq!(number_after(u64::MAX, 1), None);
}

#[test]
fn each_cause_keeps_its_stored_text() {
    for (reason, text) in [
        (PauseReason::Manual, "manual"),
        (PauseReason::PrepaidFunding, "prepaid_funding"),
        (PauseReason::Inactivity, "inactivity"),
        (PauseReason::SpendStop, "spend_stop"),
        (PauseReason::CreditStop, "credit_stop"),
    ] {
        assert_eq!(stored_pause_cause(reason), text);
    }
}

#[test]
fn each_retained_pause_keeps_its_reason() {
    for (cause, expected) in [
        (RetainedPauseCause::Manual, PauseReason::Manual),
        (
            RetainedPauseCause::PrepaidFunding,
            PauseReason::PrepaidFunding,
        ),
        (
            RetainedPauseCause::Inactivity { eligible_at: AT },
            PauseReason::Inactivity,
        ),
        (RetainedPauseCause::SpendStop, PauseReason::SpendStop),
        (RetainedPauseCause::CreditStop(7), PauseReason::CreditStop),
    ] {
        assert_eq!(pause_reason(&cause), expected);
    }
}

#[test]
fn only_an_explicit_request_takes_a_different_image() {
    use SandboxReviveCause::*;
    let paused = paused();
    let lease = lease(MajorOpKind::ReviveSandbox);
    let image = &paused.retained_runtime_binding().unwrap().runtime_version;
    let other = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    for cause in [
        AgentMessage,
        WorkspaceCreation,
        AgentCreation,
        ExplicitRequest,
        TriggerLaunch,
        ImageDrift,
        RuntimeLost,
    ] {
        for (target, allowed) in [
            (None, true),
            (Some(image.as_str()), false),
            (Some(other.as_str()), cause == ExplicitRequest),
        ] {
            let mut request = request(target);
            request.cause = cause;
            let revived = reviving_sandbox(&paused, &doc! {}, &request, &lease);
            if allowed {
                assert_eq!(revived.unwrap().pending_followup_update(), target);
            } else {
                assert!(conflicts(revived), "{cause:?} {target:?}");
            }
        }
    }
}
