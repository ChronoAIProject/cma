use cma_operation_runner::fenced_timeout::provision_store_rules::{
    cold_home_replay, cold_publication_receipt_matches, ColdHomeAck, ColdHomeMarker, ColdHomeReplay,
};
use cma_sandbox_domain::lease::MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};

#[test]
fn bootstrap_receipt_keeps_the_original_key_and_current_fence() {
    for (kind, fence, key, allowed) in [
        (ProvisionSandbox, 9, "initial", true),
        (ProvisionSandbox, 8, "initial", false),
        (ProvisionSandbox, 9, "replacement", false),
        (ClaimPreparedSandbox, 9, "initial", false),
    ] {
        assert_eq!(
            cold_publication_receipt_matches(kind, 9, "initial", fence, key),
            allowed,
        );
    }
}

#[test]
fn home_replay_decodes_before_refusing_legacy_acknowledgements() {
    use ColdHomeAck::{Absent, Decoded, Qualified, Stored};
    use ColdHomeMarker::{Legacy, Other, SingleSend};
    use ColdHomeReplay::{Accept, Conflict, Decode, Observe, VerifyOriginal};

    for (marker, acknowledgement, route) in [
        (Other, Stored, Conflict),
        (Legacy, Absent, Observe),
        (Legacy, Stored, Decode),
        (Legacy, Decoded, Conflict),
        (Legacy, Qualified(true), Conflict),
        (SingleSend, Absent, Observe),
        (SingleSend, Stored, Decode),
        (SingleSend, Decoded, VerifyOriginal),
        (SingleSend, Qualified(true), Accept),
        (SingleSend, Qualified(false), Conflict),
    ] {
        assert_eq!(cold_home_replay(marker, acknowledgement), route);
    }
}
