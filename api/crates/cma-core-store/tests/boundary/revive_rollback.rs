use super::create_rollback::cold_startup;
use super::operation_phase::Unanswered;
use super::retained_decisions::agent;
use super::retained_revive_readback::revive;
use super::sandbox_operation_completion::fenced;
use cma_core_store::retained_provider_readback::revive_readback::RetainedReviveRecords;
use cma_core_store::sandbox_transactions::operation_completion_rules::terminal_replay;
use cma_core_store::sandbox_transactions::revive_rollback::rules::*;
use cma_core_store::sandbox_transactions::revive_rollback::{
    rollback_rows, rollback_write, working_agent_filter, ReviveRollback, ReviveRollbackCalls,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, RollbackCause,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, SandboxEventKind, SandboxStatus};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

const AT: &str = "2027-01-01T00:00:00Z";
const EVIDENCE: &str = "evidence";

impl RetainedReviveRecords for Unanswered {
    fn decode_sandbox(&self, _row: &Document) -> Result<Sandbox, SandboxStoreError> {
        panic!("no Sandbox row was read")
    }

    fn decode_agent(&self, _row: &Document) -> Result<Agent, SandboxStoreError> {
        panic!("no Agent row was read")
    }

    fn pending_deletions<'a>(
        &'a self,
        _session: &'a mut ClientSession,
        _sandbox: &'a Sandbox,
        _op_fence: u64,
    ) -> BoxFuture<'a, Result<Vec<RetainedDirectoryTombstone>, ApplyError>> {
        panic!("no deletion was read")
    }
}

/// Without a server no step of another owner is reached.
fn unread() -> ReviveRollbackCalls<Unanswered, (), u8> {
    ReviveRollbackCalls {
        encode: |_| panic!("no Sandbox is written"),
        issued: |_, _, _, _, _| panic!("no credential was read"),
        revoke: |_, _, _, _, _, _| panic!("nothing is revoked"),
        fail_trigger: |_, _, _, _, _| panic!("no command is settled"),
        fail_agent: |_, _, _, _, _| panic!("no command is settled"),
        append_event: |_, _, _, _, _| panic!("no event is written"),
        wake: |_| panic!("nobody is woken"),
    }
}

fn rolling_back() -> OperationContext {
    let mut ctx = revive();
    ctx.lease.phase = OpExecPhase::FencingRollback;
    ctx
}

fn failure() -> CommandFailure {
    CommandFailure {
        code: CommandFailureCode::SandboxReviveTimeout,
        at: AT.into(),
    }
}

fn rollback(ctx: &OperationContext) -> ReviveRollback<'static> {
    ReviveRollback {
        proof: fenced(ctx),
        cause: RollbackCause::Deadline,
        failure: failure(),
        proof_sha256: EVIDENCE,
    }
}

/// Ask with the proof of a fenced Revive, whatever the operation says.
async fn publish(ctx: &OperationContext) -> Result<Confirmed<()>, SandboxStoreError> {
    let store = Unanswered::new(None).await;
    store
        .core
        .publish_rolled_back_revive(
            (&store, &()),
            ctx,
            rollback(&rolling_back()),
            |_| panic!("no Sandbox was read"),
            &unread(),
        )
        .await
}

#[test]
fn only_a_fenced_revive_is_rolled_back() {
    use MajorOpKind::{PauseSandbox, ReviveSandbox};
    use OpExecPhase::{Executing, FencingRollback};
    let sandbox = OperationResource::Sandbox;
    let agent = OperationResource::Agent("agent".into());
    let workspace = OperationResource::Workspace("workspace".into());
    assert!(revive_rolls_back(&sandbox, ReviveSandbox, FencingRollback));
    assert!(!revive_rolls_back(&sandbox, ReviveSandbox, Executing));
    assert!(!revive_rolls_back(&sandbox, PauseSandbox, FencingRollback));
    for resource in [agent, workspace] {
        for phase in [Executing, FencingRollback] {
            assert!(!revive_rolls_back(&resource, ReviveSandbox, phase));
        }
    }
}

#[test]
fn a_missing_row_is_a_replay_only_with_its_receipt() {
    assert_eq!(terminal_replay(Some(doc! {})), Confirmed::Replayed(()));
    assert_eq!(terminal_replay(None::<Document>), Confirmed::Superseded);
}

#[test]
fn an_issued_credential_spends_its_generation() {
    assert_eq!(spent_generation(Some(&"key"), 4), Some(4));
    assert_eq!(spent_generation(None::<&u8>, 4), None);
}

#[tokio::test]
async fn a_foreign_operation_reads_nothing() {
    let mut child = rolling_back();
    child.resource = OperationResource::Agent("agent".into());
    let mut part = rolling_back();
    part.resource = OperationResource::Workspace("workspace".into());
    for foreign in [revive(), child, part] {
        assert_eq!(publish(&foreign).await, Ok(Confirmed::Superseded));
    }
}

#[tokio::test]
async fn an_unanswered_fence_stages_nothing() {
    assert!(matches!(
        publish(&rolling_back()).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
}

#[test]
fn a_replay_repeats_the_cause_and_the_evidence() {
    let ctx = rolling_back();
    let rows = rollback_rows(&ctx, &rollback(&ctx)).unwrap();
    let cause = rows.current.get("op_rollback_cause").unwrap();
    assert_ne!(cause, &Bson::Null);
    assert_eq!(rows.replay.get("op_rollback_cause"), Some(cause));
    assert!(!rows.current.contains_key("op_revive_rollback_sha256"));
    assert_eq!(
        rows.replay.get_str("op_revive_rollback_sha256").unwrap(),
        EVIDENCE
    );
    assert_ne!(rows.current, rows.replay);
}

#[test]
fn a_rollback_stores_its_receipt_and_clears_the_revive() {
    let ctx = rolling_back();
    let previous = cold_startup().0;
    let event = SandboxEventKind::StatusChanged {
        from: SandboxStatus::Reviving,
        to: SandboxStatus::Paused,
    };
    let (mutation, companion) = rollback_write(
        (&previous, &previous),
        &[agent()],
        (&rollback(&ctx), &event),
        Some(&"key"),
        |_| Ok(doc! {"status": "paused", "pending_followup_update": "op"}),
    )
    .unwrap();
    assert_eq!(
        mutation,
        doc! {
            "$set": {"status": "paused", "op_revive_rollback_sha256": EVIDENCE},
            "$unset": {
                "pending_followup_update": "",
                "op_retry_at_ms": "",
                "op_revive_credential_renewal": "",
                "op_revive_trigger_command_id": "",
            },
        }
    );
    assert_eq!(
        companion.get_array("paused_agents").unwrap(),
        &vec![Bson::from(agent().id.as_str())]
    );
    assert_eq!(companion.get_str("credential_target").unwrap(), "key");
    assert_eq!(
        companion.get_i64("previous_revision").unwrap(),
        i64::try_from(previous.revision).unwrap()
    );
    let (_, kept) = rollback_write(
        (&previous, &previous),
        &[],
        (&rollback(&ctx), &event),
        None::<&u8>,
        |_| Ok(doc! {}),
    )
    .unwrap();
    assert_eq!(kept.get("credential_target"), Some(&Bson::Null));
}

#[test]
fn an_agent_with_an_open_turn_still_works() {
    let filter = working_agent_filter("sbx_fixture");
    assert_eq!(filter.get_str("sandbox_id").unwrap(), "sbx_fixture");
    assert_eq!(filter.get_array("$or").unwrap().len(), 3);
}
