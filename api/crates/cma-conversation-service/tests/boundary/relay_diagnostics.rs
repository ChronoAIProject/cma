use cma_conversation_service::relay_diagnostics::{AuthorityCheck, RecoveryTrigger, Refusal};

#[test]
fn has_the_original_refusal_and_authority_labels() {
    let changed = Refusal::AuthorityChanged(AuthorityCheck::FilePreviewIdentity);
    assert_eq!(changed.as_str(), "authority_changed");
    assert_eq!(changed.authority_check(), Some("file_preview_identity"));
    assert_eq!(Refusal::OwnerMissing.as_str(), "owner_missing");
    assert_eq!(Refusal::OwnerMissing.authority_check(), None);
    assert_eq!(
        AuthorityCheck::FilePreviewIdentity.as_str(),
        "file_preview_identity"
    );
    assert_eq!(AuthorityCheck::SignedReceiver.as_str(), "signed_receiver");
}

#[test]
fn has_the_original_recovery_trigger_labels() {
    assert_eq!(
        RecoveryTrigger::PeerConnectionFailed.as_str(),
        "peer_connection_failed"
    );
    assert_eq!(
        RecoveryTrigger::PeerOwnerHandoff.as_str(),
        "peer_owner_handoff"
    );
    assert_eq!(
        RecoveryTrigger::VerifiedWriteNotEntered.as_str(),
        "verified_write_not_entered"
    );
}
