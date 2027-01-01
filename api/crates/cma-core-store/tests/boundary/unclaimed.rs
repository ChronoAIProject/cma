use cma_core_store::agent_commands::unclaimed::rules::{
    refusal_writes, retains_refusal_identity, revive_owns_command, RefusalWrite,
};

#[test]
fn revive_owns_only_its_admitted_command() {
    assert!(revive_owns_command(Some("admitted"), true));
    assert!(!revive_owns_command(Some("admitted"), false));
    assert!(!revive_owns_command(Some("queued"), true));
    assert!(!revive_owns_command(None, true));
}

#[test]
fn refusal_requires_the_exact_receipt_and_key() {
    assert!(retains_refusal_identity(
        &17,
        &17,
        "key-1",
        "key-1",
        PartialEq::eq
    ));
    assert!(!retains_refusal_identity(
        &18,
        &17,
        "key-1",
        "key-1",
        PartialEq::eq
    ));
    assert!(!retains_refusal_identity(
        &17,
        &17,
        "key-2",
        "key-1",
        PartialEq::eq
    ));
}

#[test]
fn parent_and_command_must_succeed_before_release() {
    assert_eq!(
        refusal_writes(),
        [
            RefusalWrite::FenceParent,
            RefusalWrite::WriteCommand,
            RefusalWrite::ReleaseBudget
        ]
    );
}
