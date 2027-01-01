use super::image_update_permits::{conflicts, sandbox, unavailable};
use super::operation_phase::Unanswered;
use super::played_server::{self, refused, sent};
use super::retained_admission::{pause_calls, revive_calls};
use super::retained_revive_readback::unreachable_session;
use super::revive_publication::unwritten;
use super::sandbox_operation_completion::update;
use cma_core_store::agent_log_segments::transaction_scope::TransactionScope;
use cma_core_store::sandbox_transactions::command_successor::{
    CommandSuccession, LifecycleAdmission, ShardOwner,
};
use cma_core_store::sandbox_transactions::lifecycle_command::{
    action, answer, cancellation_write, command_receipt, origin, pause_cause, require_target,
    retained_command_epoch, revive_needs_credit, started_operation, LifecycleCommandCalls,
};
use cma_core_store::sandbox_transactions::lifecycle_command_rules::*;
use cma_core_store::sandbox_transactions::lost_revive::{
    LifecycleCommandReceipt, LostReviveRecords,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::admission::AdmissionRequest;
use cma_sandbox_domain::OpExecPhase::{Executing, FencingRollback};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    SandboxLifecycleCommand, SandboxLifecycleCommandDisposition, SandboxLifecycleCommandOutcome,
    SandboxLifecycleCommandResult, SandboxLifecyclePauseCause, SandboxStoreError,
};
use layer2_core::sandbox::{
    Agent, Sandbox, SandboxEvent, SandboxEventKind, SandboxReviveCause, SandboxStatus,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Bson, Document, Timestamp};
use mongodb::error::Error;

const AT: &str = "2027-01-01T00:00:00Z";

impl LostReviveRecords for Unanswered {
    fn revive_child_lease(
        &self,
        _agent: &Agent,
        _revive: &ActiveOpLease,
        _abandoned: Option<&ActiveOpLease>,
    ) -> Result<ActiveOpLease, SandboxStoreError> {
        unwritten("no Agent was read")
    }
}

impl CommandSuccession for Unanswered {
    fn shard_owner(&self, _shard: u16) -> Option<ShardOwner> {
        unwritten("no Sandbox was read")
    }

    fn retained_successor<'a>(
        &'a self,
        _row: &'a Document,
        _kind: MajorOpKind,
        _operation_id: &'a str,
        _member: &'a str,
    ) -> BoxFuture<'a, Result<ActiveOpLease, ApplyError>> {
        unwritten("no operation is numbered")
    }
}

/// Without a server no step after the first read is reached.
fn unread() -> LifecycleCommandCalls<Unanswered, u8, (), ()> {
    LifecycleCommandCalls {
        credit: |_, _| unwritten("no payer is asked"),
        open: |_, _| unwritten("no session is opened"),
        encode: |_| unwritten("no Sandbox is written"),
        active_member: |_, _| unwritten("no rollback was read"),
        check_credit: |_, _, _, _| unwritten("no payer is judged"),
        record_saved: |_, _, _, _| unwritten("no usage is saved"),
        append_event: |_, _, _, _, _| unwritten("no event is written"),
        await_readback: |_| unwritten("no commit was sent"),
        wake: |_, _| unwritten("nobody is woken"),
        pause: pause_calls(),
        revive: revive_calls(),
    }
}

fn resting(status: SandboxStatus) -> Sandbox {
    let mut sandbox = sandbox(&update(Executing));
    sandbox.status = status;
    sandbox.hydrate_operation_lease(None);
    if status == SandboxStatus::Active {
        sandbox.runtime = sandbox.lifecycle.suspended_runtime.take().map(|held| *held);
        sandbox.lifecycle.home_recovery = None;
    }
    sandbox
}

fn pausing() -> Sandbox {
    let mut sandbox = resting(SandboxStatus::Active);
    let kind = MajorOpKind::PauseSandbox;
    let lease = ActiveOpLease::successor(None, "pause-a".into(), kind, "member".into(), 0);
    sandbox.status = SandboxStatus::Pausing;
    sandbox.hydrate_operation_lease(lease);
    sandbox
}

fn pause(sandbox: &Sandbox) -> SandboxLifecycleCommand {
    SandboxLifecycleCommand::pause(sandbox.id.clone(), sandbox.owner.clone(), AT.into(), None)
}

fn revive(sandbox: &Sandbox) -> SandboxLifecycleCommand {
    let cause = SandboxReviveCause::ExplicitRequest;
    SandboxLifecycleCommand::revive(sandbox.id.clone(), sandbox.owner.clone(), AT.into(), cause)
}

#[tokio::test]
async fn a_foreign_command_reads_no_row() {
    let active = resting(SandboxStatus::Active);
    let own = pause(&active);
    require_target(&active, &own).unwrap();
    require_target(&active, &own.clone().at_revision(active.revision)).unwrap();
    let later = own.clone().at_revision(active.revision + 1);
    assert!(conflicts(require_target(&active, &later)));

    let (mut sandbox, mut owner) = (later, own);
    sandbox.sandbox_id = SandboxId("another".into());
    owner.owner = SubjectId("another".into());
    let store = Unanswered::new(None).await;
    let (client, server) = played_server::start().await;
    let core = cma_core_store::CoreStore::new(client.database(played_server::DATABASE));
    for foreign in [sandbox, owner] {
        let mut session = client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        assert_eq!(sent(&server), ["aggregate"]);
        let (write, authority) = ((&active, &foreign), LifecycleAdmission::Command);
        let staged = core
            .stage_lifecycle_command(&store, scope, write, authority, None, &unread())
            .await;
        assert!(matches!(
            staged,
            Err(ApplyError::Domain(SandboxStoreError::NotFound))
        ));
        assert!(sent(&server).is_empty());
        session.abort_transaction().await.unwrap();
        assert_eq!(sent(&server), ["abortTransaction"]);
    }
}

#[tokio::test]
async fn an_unanswered_read_stages_no_command() {
    let store = Unanswered::new(None).await;
    let active = resting(SandboxStatus::Active);
    let (client, server) = played_server::start().await;
    let core = cma_core_store::CoreStore::new(client.database(played_server::DATABASE));
    server.lock().unwrap().find("sandboxes", refused());
    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let (command, authority) = (pause(&active), LifecycleAdmission::Command);
    let write = (&active, &command);
    let staged = core
        .stage_lifecycle_command(&store, scope, write, authority, None, &unread())
        .await;
    assert!(matches!(staged, Err(ApplyError::Driver(_))));
    assert_eq!(sent(&server), ["aggregate", "find sandboxes"]);
    session.abort_transaction().await.unwrap();
    assert_eq!(sent(&server), ["abortTransaction"]);
}

#[test]
fn only_an_eligible_sandbox_starts_an_operation() {
    let (active, paused) = (
        resting(SandboxStatus::Active),
        resting(SandboxStatus::Paused),
    );
    let paused_now = FreshCommand::Start {
        request: AdmissionRequest::Pause,
        kind: MajorOpKind::PauseSandbox,
    };
    let revived_now = FreshCommand::Start {
        request: AdmissionRequest::Revive,
        kind: MajorOpKind::ReviveSandbox,
    };
    assert_eq!(started_operation(&active, &pause(&active)), paused_now);
    assert_eq!(started_operation(&paused, &revive(&paused)), revived_now);
    let mut stopped = active.clone();
    stopped.runtime = None;
    let refused = started_operation(&stopped, &pause(&stopped));
    assert_eq!(refused, FreshCommand::NotEligible);

    let unasked = |_: CommandAction| unwritten("no eligibility is read");
    for (action, status) in [
        (CommandAction::Pause, SandboxStatus::Pausing),
        (CommandAction::Pause, SandboxStatus::Paused),
        (CommandAction::Pause, SandboxStatus::Failed),
        (CommandAction::Revive, SandboxStatus::Pausing),
        (CommandAction::Revive, SandboxStatus::Active),
        (CommandAction::Revive, SandboxStatus::Reviving),
    ] {
        let fresh = fresh_command(action, status, unasked);
        assert_eq!(fresh, FreshCommand::Continue);
    }
}

#[tokio::test]
async fn only_a_parked_rollback_is_revived_again() {
    let store = Unanswered::new(None).await;
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[],
        placement_revision: 3,
    };
    for status in [SandboxStatus::Paused, SandboxStatus::Active] {
        let admitted = store
            .core
            .admit_after_lost_revive(&store, &resting(status), &scope, &unread())
            .await;
        assert_eq!(admitted, Ok(false));
    }
}

#[tokio::test]
async fn an_unopened_session_ends_the_command() {
    let store = Unanswered::new(None).await;
    let paused = resting(SandboxStatus::Paused);
    let mut calls = unread();
    calls.open = |_, member| {
        assert_eq!(member, None);
        Box::pin(async { Err(SandboxStoreError::GlobalCapacityReached) })
    };
    let commit = |command, calls| {
        let (core, store, paused) = (&store.core, &store, &paused);
        async move {
            core.commit_lifecycle_command(
                store,
                paused,
                &command,
                LifecycleAdmission::Command,
                &calls,
            )
            .await
        }
    };
    // A Pause asks for no payer.
    let refused = commit(pause(&paused), calls).await;
    assert_eq!(refused, Err(SandboxStoreError::GlobalCapacityReached));

    let mut calls = unread();
    calls.credit = |_, _| Box::pin(async { None });
    calls.open = |_, _| Box::pin(async { Err(SandboxStoreError::GlobalCapacityReached) });
    let refused = commit(revive(&paused), calls).await;
    assert_eq!(refused, Err(SandboxStoreError::GlobalCapacityReached));
}

#[tokio::test]
async fn an_unanswered_read_ends_the_command() {
    let store = Unanswered::new(None).await;
    let active = resting(SandboxStatus::Active);
    let mut calls = unread();
    calls.open = |_, _| {
        Box::pin(async {
            let (_, _, session) = unreachable_session().await;
            Ok((session.into(), None))
        })
    };
    let (command, authority) = (pause(&active), LifecycleAdmission::Command);
    let ended: Result<SandboxLifecycleCommandResult, _> = store
        .core
        .commit_lifecycle_command(&store, &active, &command, authority, &calls)
        .await;
    assert!(unavailable(ended));
}

fn event(sandbox: &Sandbox, seq: u64) -> SandboxEvent {
    SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq,
        appended_at: AT.into(),
        kind: cancelled(),
    }
}

fn cancelled() -> SandboxEventKind {
    SandboxEventKind::PauseCancellationRequested {
        op_id: "pause-a".into(),
        op_fence: 1,
    }
}

#[tokio::test]
async fn a_missed_bound_leaves_the_commit_unknown() {
    let store = Unanswered::new(None).await;
    let receipt = || LifecycleCommandReceipt {
        event: event(&pausing(), 4),
        digest: "digest".into(),
    };
    let (_, _, mut session) = unreachable_session().await;
    let lost = || Error::custom("no reply");
    let untimed = store
        .core
        .confirm_lifecycle_command(&session, receipt(), lost(), |_| {
            unwritten("no time is known")
        })
        .await;
    assert!(unavailable(untimed));

    session.advance_operation_time(Timestamp {
        time: 7,
        increment: 1,
    });
    let missed = store
        .core
        .confirm_lifecycle_command(&session, receipt(), lost(), |_| {
            Box::pin(async { Err("bound".to_owned()) })
        })
        .await;
    assert_eq!(missed, Err(SandboxStoreError::Unavailable("bound".into())));
    let missing = store
        .core
        .confirm_lifecycle_command(&session, receipt(), lost(), |_| {
            Box::pin(async { Ok(Ok(None)) })
        })
        .await;
    assert!(unavailable(missing));
}

#[test]
fn a_receipt_covers_the_whole_result() {
    let sandbox = pausing();
    let receipt =
        |row: &Document, sandbox: &Sandbox| command_receipt(row, sandbox, AT, cancelled());
    let row = doc! { "last_seq": 3_i64 };
    let first = receipt(&row, &sandbox).unwrap();
    assert_eq!(first.event, event(&sandbox, 4));
    assert_eq!(receipt(&row, &sandbox).unwrap().digest, first.digest);

    let mut renewed = sandbox.clone();
    let mut lease = sandbox.operation_lease().unwrap().clone();
    lease.phase = FencingRollback;
    renewed.hydrate_operation_lease(Some(lease));
    let mut revised = sandbox.clone();
    revised.revision += 1;
    for changed in [renewed, revised] {
        assert_ne!(receipt(&row, &changed).unwrap().digest, first.digest);
    }
    let later = receipt(&doc! { "last_seq": 4_i64 }, &sandbox).unwrap();
    assert_ne!(later.digest, first.digest);
    for damaged in [doc! {}, doc! { "last_seq": 3 }, doc! { "last_seq": -1_i64 }] {
        assert!(matches!(
            receipt(&damaged, &sandbox),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
        ));
    }
}

#[tokio::test]
async fn an_unanswered_mark_leaves_no_receipt() {
    let store = Unanswered::new(None).await;
    let (_, _, mut session) = unreachable_session().await;
    let row = doc! { "last_seq": 3_i64 };
    let marked = store
        .core
        .mark_lifecycle_command(&mut session, &row, &pausing(), AT, cancelled())
        .await;
    assert!(matches!(marked, Err(ApplyError::Driver(_))));
}

fn encoded(sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
    Ok(doc! { "status": sandbox.status.as_str(), "revision": sandbox.revision as i64 })
}

#[test]
fn a_cancellation_names_the_exact_operation() {
    let held = pausing();
    let mut next = held.clone();
    let mut lease = held.operation_lease().unwrap().clone();
    lease.phase = FencingRollback;
    next.hydrate_operation_lease(Some(lease));
    next.revision += 1;
    let row = doc! { "op_lease": { "op_id": "pause-a" }, "owner_epoch": 3_i64 };
    let (filter, change) = cancellation_write(&row, &held, &next, &cancelled(), encoded).unwrap();
    let named = filter.to_string();
    for part in [
        format!("\"_id\": \"{}\"", held.id.as_str()),
        format!("\"owner\": \"{}\"", held.owner.as_str()),
        format!("\"revision\": {}", held.revision),
        "\"owner_epoch\": 3".into(),
        "\"op_lease\": { \"op_id\": \"pause-a\" }".into(),
        "\"channel_reuse_cleanup_execution\": { \"$exists\": false }".into(),
    ] {
        assert!(named.contains(&part), "{part} in {named}");
    }
    assert_eq!(
        change,
        doc! { "$set": {
            "status": "pausing", "revision": next.revision as i64,
            "op_lease.phase": "fencing_rollback", "op_rollback_cause": "effect_refused",
        } }
    );
    let other = SandboxEventKind::RecoveryPauseCancelled {
        op_id: "pause-a".into(),
        op_fence: 1,
    };
    let (unnumbered, change) =
        cancellation_write(&doc! { "op_lease": 1 }, &held, &next, &other, encoded).unwrap();
    assert!(unnumbered.to_string().contains("\"owner_epoch\": null"));
    assert_eq!(
        change,
        doc! { "$set": { "status": "pausing", "revision": next.revision as i64 } }
    );
}

#[tokio::test]
async fn a_cancellation_without_an_operation_writes_nothing() {
    let store = Unanswered::new(None).await;
    let (held, rested) = (pausing(), resting(SandboxStatus::Active));
    let (owned, free) = (doc! { "op_lease": 1 }, doc! {});
    for (row, expected, next) in [
        (&owned, &rested, &held),
        (&owned, &held, &rested),
        (&free, &held, &held),
    ] {
        let (_, _, mut session) = unreachable_session().await;
        let (parent, event) = ((expected, row), cancelled());
        let staged = store
            .core
            .stage_lifecycle_cancellation(&store, &mut session, parent, (next, &event), &unread())
            .await;
        assert!(conflicts(staged));
    }
}

#[test]
fn a_row_without_an_epoch_starts_at_zero() {
    for (row, epoch) in [
        (doc! {}, 0),
        (doc! { "owner_epoch": Bson::Null }, 0),
        (doc! { "owner_epoch": 3 }, 3),
        (doc! { "owner_epoch": 4_i64 }, 4),
    ] {
        assert_eq!(retained_command_epoch(&row).unwrap(), epoch);
    }
    for damaged in [Bson::Int64(0), Bson::Int64(-1), Bson::Double(1.0)] {
        assert!(matches!(
            retained_command_epoch(&doc! { "owner_epoch": damaged }),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
        ));
    }
}

#[test]
fn a_running_sandbox_needs_no_credit() {
    assert!(revive_needs_credit(&resting(SandboxStatus::Paused)));
    assert!(!revive_needs_credit(&resting(SandboxStatus::Active)));
}

#[test]
fn a_command_reaches_only_its_own_sandbox() {
    let own = ("sandbox", "owner");
    assert_eq!(command_target(own, own, 7, None), CommandTarget::Held);
    assert_eq!(command_target(own, own, 7, Some(7)), CommandTarget::Held);
    assert_eq!(command_target(own, own, 7, Some(6)), CommandTarget::Changed);
    for foreign in [("other", "owner"), ("sandbox", "other")] {
        let target = command_target(own, foreign, 7, Some(6));
        assert_eq!(target, CommandTarget::Missing);
    }
}

#[test]
fn only_a_revive_asks_its_payer() {
    assert!(command_asks_payer(CommandAction::Revive));
    assert!(!command_asks_payer(CommandAction::Pause));
}

#[test]
fn only_a_lost_revive_runs_again() {
    assert_eq!(command_attempts(CommandOrigin::Caller), 1);
    assert_eq!(command_attempts(CommandOrigin::Control), 1);
    assert_eq!(command_attempts(CommandOrigin::LostRevive), 5);
}

#[test]
fn a_busy_pause_answers_its_control() {
    use CommandOrigin::{Caller, Control, LostRevive};
    assert_eq!(
        unstaged_pause(CreditHold::Busy, Control),
        UnstagedPause::NotEligible
    );
    assert_eq!(
        unstaged_pause(CreditHold::StandingUnconfirmed, Control),
        UnstagedPause::Conflict
    );
    for origin in [Caller, LostRevive] {
        for hold in [CreditHold::Busy, CreditHold::StandingUnconfirmed] {
            assert_eq!(unstaged_pause(hold, origin), UnstagedPause::Conflict);
        }
    }
}

#[test]
fn only_a_lost_revive_readmits_agents() {
    assert!(revive_readmits_agents(CommandOrigin::LostRevive));
    assert!(!revive_readmits_agents(CommandOrigin::Caller));
    assert!(!revive_readmits_agents(CommandOrigin::Control));
}

#[test]
fn only_a_cancelled_pause_names_a_cause() {
    assert_eq!(cancellation_cause(true), Some(RollbackCause::EffectRefused));
    assert_eq!(cancellation_cause(false), None);
}

#[test]
fn only_a_new_operation_counts_as_started() {
    assert!(command_started(CommandAnswer::Scheduled));
    for answer in [
        CommandAnswer::AlreadyScheduled,
        CommandAnswer::AlreadySatisfied,
        CommandAnswer::NotEligible,
    ] {
        assert!(!command_started(answer));
    }
}

#[test]
fn the_command_keeps_its_input_tags() {
    use cma_core_store::sandbox_transactions::retained_admission::RetainedPauseCause;
    let active = resting(SandboxStatus::Active);
    assert_eq!(action(&pause(&active)), CommandAction::Pause);
    assert_eq!(action(&revive(&active)), CommandAction::Revive);
    let prepaid = SandboxLifecycleCommand::pause_for_prepaid_funding(
        active.id.clone(),
        active.owner.clone(),
        AT.into(),
        None,
        active.revision,
    );
    assert_eq!(action(&prepaid), CommandAction::Pause);
    assert!(matches!(
        pause_cause::<()>(&SandboxLifecyclePauseCause::Manual),
        RetainedPauseCause::Manual
    ));
    assert!(matches!(
        pause_cause::<()>(&SandboxLifecyclePauseCause::PrepaidFunding),
        RetainedPauseCause::PrepaidFunding
    ));

    let control = super::control_records::queued_pause();
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[],
        placement_revision: 3,
    };
    assert_eq!(origin(LifecycleAdmission::Command), CommandOrigin::Caller);
    assert_eq!(
        origin(LifecycleAdmission::DurableControl(&control)),
        CommandOrigin::Control
    );
    assert_eq!(
        origin(LifecycleAdmission::LostRevive(&scope)),
        CommandOrigin::LostRevive
    );

    for (disposition, expected) in [
        (
            SandboxLifecycleCommandDisposition::Scheduled,
            CommandAnswer::Scheduled,
        ),
        (
            SandboxLifecycleCommandDisposition::AlreadyScheduled,
            CommandAnswer::AlreadyScheduled,
        ),
        (
            SandboxLifecycleCommandDisposition::AlreadySatisfied,
            CommandAnswer::AlreadySatisfied,
        ),
    ] {
        let result = SandboxLifecycleCommandResult::Accepted(SandboxLifecycleCommandOutcome {
            sandbox: active.clone(),
            disposition,
        });
        assert_eq!(answer(&result), expected);
    }
    assert_eq!(
        answer(&SandboxLifecycleCommandResult::NotEligible(active)),
        CommandAnswer::NotEligible
    );
}

#[test]
fn a_command_reads_back_only_an_unknown_commit() {
    use cma_kit_mongo::transactions::CommitResolution;
    let step = |commit| command_commit(commit, "result", 17);
    assert_eq!(
        step(CommitResolution::Committed),
        CommandCommit::Written("result")
    );
    assert_eq!(
        step(CommitResolution::Retry("retry")),
        CommandCommit::Repeat
    );
    assert_eq!(
        step(CommitResolution::Unknown("unknown")),
        CommandCommit::Unknown("result", 17, "unknown")
    );
    assert_eq!(
        step(CommitResolution::Failed("failed")),
        CommandCommit::Failed("failed")
    );
}
