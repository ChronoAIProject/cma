use cma_core_store::sandbox_transactions::command_successor_rules::{
    lifecycle_admission_action, lost_revive_placement,
};
use cma_sandbox_domain::lease::MajorOpKind;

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
