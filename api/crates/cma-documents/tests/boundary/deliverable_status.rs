use cma_documents::deliverable_reference::DeliverableStatus;
use cma_documents::deliverable_status::{
    deliverable_read_status, deliverable_revision_status, may_confirm_deliverable,
    ObservedDeliverableFailure,
};

#[test]
fn deliverable_read_outcomes_keep_the_public_status() {
    use DeliverableStatus::*;
    use ObservedDeliverableFailure as Failure;

    for (observed, expected) in [
        (Failure::ContentChanged, Changed),
        (Failure::FileMissing, Missing),
        (Failure::FileTooLarge, TooLarge),
        (Failure::FileNotReady, NotReady),
        (Failure::FileAccessRefused, Denied),
        (Failure::ArtifactAccessRefused, Denied),
        (Failure::DocumentMissing, Denied),
        (Failure::Other, Unavailable),
    ] {
        assert_eq!(deliverable_read_status(Err(observed)), expected);
    }
    for (status, json) in [
        (Ready, "ready"),
        (Unchecked, "unchecked"),
        (Changed, "changed"),
        (VersionChanged, "version_changed"),
        (Missing, "missing"),
        (Denied, "denied"),
        (NotReady, "not_ready"),
        (TooLarge, "too_large"),
        (Unavailable, "unavailable"),
    ] {
        assert_eq!(deliverable_read_status(Ok(status)), status);
        assert_eq!(
            serde_json::to_value(status).unwrap(),
            serde_json::json!(json)
        );
    }
}

#[test]
fn deliverable_revision_keeps_valid_retained_bytes() {
    assert_eq!(deliverable_revision_status(1, 1), DeliverableStatus::Ready);
    assert_eq!(
        deliverable_revision_status(2, 1),
        DeliverableStatus::VersionChanged,
    );
    assert_eq!(
        deliverable_revision_status(1, u64::MAX),
        DeliverableStatus::VersionChanged,
    );
}

#[test]
fn deliverable_receipts_require_verified_bytes() {
    use DeliverableStatus::*;
    for status in [Ready, VersionChanged] {
        assert!(may_confirm_deliverable(status));
    }
    for status in [
        Unchecked,
        Changed,
        Missing,
        Denied,
        NotReady,
        TooLarge,
        Unavailable,
    ] {
        assert!(!may_confirm_deliverable(status));
    }
}
