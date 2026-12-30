use cma_sandbox_adapter::aborted_cleanup_rules::{
    checkpoint_uid, owner_reference_uid, CheckpointUid,
};

#[test]
fn aborted_cleanup_preserves_checkpoint_identity() {
    assert_eq!(
        checkpoint_uid(None, "claim-new"),
        CheckpointUid::Record("claim-new")
    );
    assert_eq!(
        checkpoint_uid(Some("claim-new"), "claim-new"),
        CheckpointUid::Keep
    );
    assert_eq!(
        checkpoint_uid(Some("claim-old"), "claim-new"),
        CheckpointUid::Conflict
    );
}

#[test]
fn aborted_cleanup_takes_first_exact_nonempty_owner_uid() {
    let owners = [
        ("other-version", "Sandbox", "member", "wrong-version"),
        ("version", "SandboxClaim", "member", "wrong-kind"),
        ("version", "Sandbox", "other", "wrong-name"),
        ("version", "Sandbox", "member", ""),
        ("version", "Sandbox", "member", "first"),
        ("version", "Sandbox", "member", "second"),
    ];
    assert_eq!(
        owner_reference_uid(&owners, "version", "Sandbox", "member"),
        Some("first")
    );
    assert_eq!(
        owner_reference_uid(&owners, "version", "Sandbox", "missing"),
        None
    );
    assert_eq!(
        owner_reference_uid(&[], "version", "Sandbox", "member"),
        None
    );
}
