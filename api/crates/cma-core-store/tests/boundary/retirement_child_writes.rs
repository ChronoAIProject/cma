use cma_core_store::sandbox_storage::retirement_child_writes::{
    adds_obligation,
    rules::{
        adds_item, child_insert_attempt, child_insert_step, child_settlement_plan,
        child_settlement_result, ChildInsertEnd, ChildInsertStep,
    },
};
use cma_core_store::{sandbox_transactions::ApplyError, CoreStore};
use cma_kit_mongo::{guarded::TransitionOutcome, transactions::CommitResolution};
use layer2_core::sandbox::{store::SandboxStoreError, AgentCleanupDebt, AgentEffect};
use mongodb::{bson::doc, Client};

use super::retained_decisions::agent;

#[test]
fn a_child_insertion_has_five_attempts() {
    assert!((0..5).all(child_insert_attempt));
    assert!([5, 6, usize::MAX]
        .into_iter()
        .all(|late| !child_insert_attempt(late)));
}

#[test]
fn only_a_confirmed_commit_stores_the_child() {
    use ChildInsertStep::{Again, Finished, Unavailable};
    use CommitResolution::{Committed, Failed, Retry, Unknown};
    let judge = |end| child_insert_step(end, "conflict", "duplicate");
    for (resolution, step) in [
        (Committed, Finished(Ok(()))),
        (Retry("lost"), Again),
        (Unknown("no answer"), Unavailable("no answer")),
        (Failed("refused"), Unavailable("refused")),
    ] {
        assert_eq!(judge(ChildInsertEnd::Sent(resolution)), step);
    }
    assert_eq!(judge(ChildInsertEnd::Fenced), Finished(Err("conflict")));
    for (retryable, duplicate, step) in [
        (true, false, Again),
        (true, true, Again),
        (false, true, Finished(Err("duplicate"))),
        (false, false, Unavailable("body")),
    ] {
        let end = ChildInsertEnd::Failed {
            retryable,
            duplicate,
            error: "body",
        };
        assert_eq!(judge(end), step);
    }
}

#[test]
fn a_settlement_names_the_operation_its_fence_and_the_revision() {
    let plan = child_settlement_plan(4, 7);
    assert_eq!((plan.status, plan.lease_operation), ("deleted", "op_id"));
    assert_eq!(plan.lease_fence, ("op_fence", 4));
    assert_eq!(plan.update, ("$set", "agent_settled_operation"));
    assert_eq!(plan.operation, "operation_id");
    assert_eq!(plan.fence, ("op_fence", 4));
    assert_eq!(plan.generation, ("observation_generation", 7));
}

#[test]
fn only_an_applied_write_settles_the_agent() {
    use TransitionOutcome::{Applied, StaleFence, Superseded};
    let judge = |outcome| child_settlement_result(outcome, "conflict");
    assert_eq!(judge(Ok(Applied)), Ok(()));
    assert_eq!(judge(Ok(StaleFence)), Err("conflict"));
    assert_eq!(judge(Ok(Superseded)), Err("conflict"));
    assert_eq!(judge(Err("driver")), Err("driver"));
}

#[test]
fn new_work_differs_from_every_stored_item() {
    for (previous, next, added) in [
        (&[][..], &[][..], false),
        (&[], &[1], true),
        (&[1, 2], &[2, 1, 1], false),
        (&[1, 2], &[2], false),
        (&[1, 2], &[2, 3], true),
        (&[1], &[], false),
    ] {
        let found = adds_item(previous, next, |left: &u8, right: &u8| left == right);
        assert_eq!(found, added, "{previous:?} to {next:?}");
    }
    // The stored item is the first argument of the comparison.
    assert!(!adds_item(&[1], &[2], |stored, next| stored < next));
    assert!(adds_item(&[2], &[1], |stored, next| stored < next));
}

#[test]
fn a_debt_is_known_only_with_its_own_effect_operation_and_digest() {
    let debt = |effect, operation: &str, digest: &str| AgentCleanupDebt {
        effect,
        operation_id: operation.into(),
        request_sha256: digest.repeat(64),
    };
    let with = |debts: &[&AgentCleanupDebt]| {
        let mut agent = agent();
        agent.work.cleanup_debt = debts.iter().copied().cloned().collect();
        agent
    };
    let same = debt(AgentEffect::AddWorktree, "fixture-first", "a");
    let stored = with(&[&same]);
    assert!(adds_obligation(&with(&[]), &stored));
    for next in [with(&[]), with(&[&same]), with(&[&same, &same])] {
        assert!(!adds_obligation(&stored, &next));
    }
    for changed in [
        debt(AgentEffect::RemoveWorktree, "fixture-first", "a"),
        debt(AgentEffect::AddWorktree, "fixture-second", "a"),
        debt(AgentEffect::AddWorktree, "fixture-first", "b"),
    ] {
        assert!(adds_obligation(&stored, &with(&[&changed])), "{changed:?}");
        assert!(adds_obligation(&stored, &with(&[&same, &changed])));
        let both = with(&[&same, &changed]);
        assert!(!adds_obligation(&both, &with(&[&changed, &same])));
    }
}

/// Both refusals come before the first message to the server.
#[tokio::test]
async fn a_settlement_that_cannot_be_built_is_corrupt() {
    let uri = "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50&connectTimeoutMS=50";
    let client = Client::with_uri_str(uri).await.unwrap();
    let store = CoreStore::new(client.database("retirement_child_writes_fixture"));
    let mut session = client.start_session().await.unwrap();
    let lease = doc! { "op_id": "fixture-retirement" };
    for (lease, fence, text) in [
        (&lease, i64::MAX as u64 + 1, "Agent retirement fence"),
        (&doc! { "owner_member": "fixture" }, 4, "op_id"),
    ] {
        let refused = store
            .settle_retired_agent(&mut session, &agent(), lease, fence)
            .await;
        let Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail))) = refused else {
            panic!("expected a corrupt settlement, got {refused:?}");
        };
        assert!(detail.contains(text), "{detail}");
    }
}
