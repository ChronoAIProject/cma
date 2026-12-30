use cma_sandbox_ops::outbox_authority_rules::*;

#[test]
fn channel_grant_authority_rule() {
    assert!(channel_grant_authority(true, true, true, true));
    assert!(!channel_grant_authority(true, true, false, true));
    assert!(!channel_grant_authority(true, true, true, false));
}

#[test]
fn channel_route_identity_rule() {
    assert!(channel_route_identity(true, true, true, true, true));
    assert!(!channel_route_identity(true, true, true, true, false));
    assert!(!channel_route_identity(false, true, true, true, true));
}

#[test]
fn channel_requalify_rule() {
    assert!(channel_requalify(true, 1, 2));
    assert!(!channel_requalify(true, 2, 2));
    assert!(!channel_requalify(false, 1, 2));
}

#[test]
fn outbox_home_fenced_rule() {
    for status in ["failed", "retiring", "retired"] {
        assert!(outbox_home_fenced(status));
    }
    for status in ["active", "installing", "retire", "retired "] {
        assert!(!outbox_home_fenced(status));
    }
}

#[test]
fn outbox_checkpoint_action_rule() {
    assert_eq!(
        outbox_checkpoint_action(None),
        CleanupCheckpointAction::Insert
    );
    assert_eq!(
        outbox_checkpoint_action(Some((true, true))),
        CleanupCheckpointAction::RetainObserved
    );
    assert_eq!(
        outbox_checkpoint_action(Some((false, false))),
        CleanupCheckpointAction::RetainStored
    );
    assert_eq!(
        outbox_checkpoint_action(Some((false, true))),
        CleanupCheckpointAction::RetainStored
    );
    assert_eq!(
        outbox_checkpoint_action(Some((true, false))),
        CleanupCheckpointAction::Replace
    );
}
