use super::retained_decisions::sandbox;
use cma_core_store::sandbox_transactions::command_successor::{
    command_successor, CommandSuccession, LifecycleAdmission, ShardOwner,
};
use cma_core_store::sandbox_transactions::command_successor_rules::{
    lifecycle_admission_action, lost_revive_placement, successor_name, OperationName,
    SuccessorAuthority, SuccessorRefusal,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{sandbox_shard_id, DeterministicKeyTree};
use mongodb::bson::{doc, Document};

#[test]
fn only_the_current_owner_continues_a_lost_revive() {
    let shards = [4, 9, 12];
    for shard in shards {
        assert!(lost_revive_placement(3, "m1", 3, "m1", &shards, shard));
    }
    assert!(!lost_revive_placement(4, "m1", 3, "m1", &shards, 9));
    assert!(!lost_revive_placement(2, "m1", 3, "m1", &shards, 9));
    assert!(!lost_revive_placement(3, "m2", 3, "m1", &shards, 9));
    assert!(!lost_revive_placement(3, "m1", 3, "m1", &shards, 5));
    assert!(!lost_revive_placement(3, "m1", 3, "m1", &[], 9));
}

#[test]
fn an_unsorted_scope_still_finds_its_shard() {
    let shards = [12, 4, 9];
    for shard in shards {
        assert!(lost_revive_placement(3, "m1", 3, "m1", &shards, shard));
    }
}

#[test]
fn every_authority_names_its_own_operation() {
    let revive = MajorOpKind::ReviveSandbox;
    let lost = SuccessorAuthority::LostRevive {
        revision: 3,
        member: "m1",
        shards: &[9],
    };
    let name = |owner, authority, revision| successor_name(owner, authority, 9, revive, revision);
    assert_eq!(
        name(
            Some((3, "m2")),
            SuccessorAuthority::Control("cmd"),
            u64::MAX
        ),
        Ok(("m2", OperationName::Control("cmd")))
    );
    assert_eq!(
        name(Some((3, "m2")), SuccessorAuthority::Command, u64::MAX),
        Ok(("m2", OperationName::Admission("revive.admit")))
    );
    assert_eq!(
        name(Some((3, "m1")), lost, 5),
        Ok(("m1", OperationName::Loss(6)))
    );
    for (owner, revision) in [((3, "m1"), u64::MAX), ((4, "m1"), 5), ((3, "m2"), 5)] {
        assert_eq!(
            name(Some(owner), lost, revision),
            Err(SuccessorRefusal::Conflict)
        );
    }
    // A missing placement is named before every other refusal.
    assert_eq!(name(None, lost, u64::MAX), Err(SuccessorRefusal::Unplaced));
}

#[test]
fn pause_and_revive_have_their_own_admission_names() {
    assert_eq!(
        lifecycle_admission_action(MajorOpKind::PauseSandbox),
        "pause.admit"
    );
    assert_eq!(
        lifecycle_admission_action(MajorOpKind::ReviveSandbox),
        "revive.admit"
    );
}

struct Placement(Option<ShardOwner>);

impl CommandSuccession for Placement {
    fn shard_owner(&self, shard: u16) -> Option<ShardOwner> {
        assert_eq!(shard, sandbox_shard_id(sandbox().id.as_str()));
        self.0.clone()
    }

    fn retained_successor<'a>(
        &'a self,
        row: &'a Document,
        kind: MajorOpKind,
        operation_id: &'a str,
        member: &'a str,
    ) -> BoxFuture<'a, Result<ActiveOpLease, ApplyError>> {
        assert_eq!(row, &doc! { "_id": "parent" });
        let lease = ActiveOpLease::successor(None, operation_id.into(), kind, member.into(), 0);
        Box::pin(async { Ok(lease.unwrap()) })
    }
}

#[tokio::test]
async fn an_operation_is_numbered_only_for_the_current_owner() {
    let expected = sandbox();
    let row = doc! { "_id": "parent" };
    let placed = Placement(Some(ShardOwner {
        member: "m1".into(),
        placement_revision: 3,
    }));
    let unplaced = command_successor(
        &Placement(None),
        &row,
        &expected,
        MajorOpKind::PauseSandbox,
        LifecycleAdmission::Command,
    )
    .await;
    assert!(matches!(
        unplaced,
        Err(ApplyError::Domain(SandboxStoreError::Unavailable(_)))
    ));

    let paused = command_successor(
        &placed,
        &row,
        &expected,
        MajorOpKind::PauseSandbox,
        LifecycleAdmission::Command,
    )
    .await
    .unwrap();
    let key = DeterministicKeyTree::new(expected.id.as_str(), "lifecycle", expected.revision)
        .supervisor_operation_key("pause.admit");
    assert_eq!(paused.op_id, key.as_str());
    assert_eq!(paused.owner_member, "m1");

    let shards = [sandbox_shard_id(expected.id.as_str())];
    let mut scope = WorkScope {
        member_instance_id: "m1",
        protocol: 1,
        buckets: &shards,
        placement_revision: 3,
    };
    let revived = command_successor(
        &placed,
        &row,
        &expected,
        MajorOpKind::ReviveSandbox,
        LifecycleAdmission::LostRevive(&scope),
    )
    .await
    .unwrap();
    assert_eq!(
        revived.op_id,
        expected.runtime_loss_operation_id(expected.revision + 1)
    );
    // A placement that has moved on does not continue the lost Revive.
    scope.placement_revision = 2;
    let moved = command_successor(
        &placed,
        &row,
        &expected,
        MajorOpKind::ReviveSandbox,
        LifecycleAdmission::LostRevive(&scope),
    )
    .await;
    assert!(matches!(
        moved,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    let mut last = expected.clone();
    last.revision = u64::MAX;
    scope.placement_revision = 3;
    let exhausted = command_successor(
        &placed,
        &row,
        &last,
        MajorOpKind::ReviveSandbox,
        LifecycleAdmission::LostRevive(&scope),
    )
    .await;
    assert!(matches!(
        exhausted,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
}
