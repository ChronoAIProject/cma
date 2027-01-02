use cma_core_store::create_rollback::terminal_home::{
    terminal_detached_home, terminal_home_ack_matches, terminal_home_dispatch_matches,
    terminal_home_read, TerminalDetachedHome, TerminalDetachedStep, TerminalHomeAck,
    TerminalHomeDispatch, TerminalHomeParent, TerminalHomeRead,
};
use cma_sandbox_domain::lease::MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};
use layer3_adapter::{
    observe_prepared_volume_receipt, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
    HomeVolumeRequest,
};

#[test]
fn detached_terminal_home_rejects_missing_or_mixed_authority() {
    use TerminalDetachedHome::{Decoded, FailedHome, Stored};
    use TerminalDetachedStep::{CheckFailedHome, CheckReceipt, Conflict, Decode, Ordinary};
    let step = terminal_detached_home::<u64, u64>;
    assert!(matches!(
        step(Stored {
            row: None,
            expected: None
        }),
        Ordinary
    ));
    assert!(matches!(
        step(Stored {
            row: Some(41),
            expected: None
        }),
        Conflict
    ));
    assert!(matches!(
        step(Stored {
            row: None,
            expected: Some(17)
        }),
        Conflict
    ));
    assert!(matches!(
        step(Stored {
            row: Some(41),
            expected: Some(17)
        }),
        Decode {
            row: 41,
            expected: 17
        }
    ));
    assert!(matches!(
        step(Decoded {
            matches_expected: true,
            has_dispatch: false
        }),
        CheckFailedHome
    ));
    assert!(matches!(
        step(Decoded {
            matches_expected: true,
            has_dispatch: true
        }),
        Conflict
    ));
    assert!(matches!(
        step(Decoded {
            matches_expected: false,
            has_dispatch: false
        }),
        Conflict
    ));
    assert!(matches!(
        step(FailedHome {
            released: false,
            has_native_pool: false
        }),
        CheckReceipt
    ));
    assert!(matches!(
        step(FailedHome {
            released: false,
            has_native_pool: true
        }),
        Conflict
    ));
}

#[test]
fn terminal_home_requires_the_original_acknowledgement_or_dispatch() {
    let request = HomeVolumeRequest {
        sandbox_id: "sandbox".into(),
        volume_id: "volume".into(),
        scope: None,
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "standard".into(),
            capacity_gib: 20,
            template_name: "fixture".into(),
            template_generation: "original".into(),
        },
    };
    let unbound = || TerminalHomeParent {
        request: &request,
        released: false,
        has_receipt: false,
        has_native_pool: false,
    };
    assert!(matches!(
        terminal_home_read(ProvisionSandbox, Some(unbound()), true),
        TerminalHomeRead::ReadAcknowledgement(original) if original == &request
    ));
    assert!(matches!(
        terminal_home_read(ClaimPreparedSandbox, Some(unbound()), true),
        TerminalHomeRead::CheckDispatch(original) if original == &request
    ));
    assert!(matches!(
        terminal_home_read(ProvisionSandbox, None, false),
        TerminalHomeRead::ConfirmAbsentDispatch
    ));

    let receipt = HomeVolumeReceipt {
        native_authority: None,
        volume_id: "volume".into(),
        request_sha256: "a".repeat(64),
        storage_reference: "storage".into(),
        storage_generation: "generation-a".into(),
    };
    let changed = HomeVolumeReceipt {
        storage_generation: "generation-b".into(),
        ..receipt.clone()
    };
    let receipt = observe_prepared_volume_receipt(&receipt);
    let changed = observe_prepared_volume_receipt(&changed);
    assert!(terminal_home_ack_matches(TerminalHomeAck::Accepted {
        retained: Some(&receipt),
        observed: &receipt,
    }));
    assert!(!terminal_home_ack_matches(TerminalHomeAck::Accepted {
        retained: Some(&receipt),
        observed: &changed,
    }));
    assert!(terminal_home_ack_matches(TerminalHomeAck::Observe));
    assert!(!terminal_home_ack_matches(TerminalHomeAck::Other {
        has_retained_receipt: false,
    }));
    assert!(terminal_home_dispatch_matches(
        true,
        TerminalHomeDispatch::Exact
    ));
    assert!(!terminal_home_dispatch_matches(
        true,
        TerminalHomeDispatch::Absent
    ));
    assert!(terminal_home_dispatch_matches(
        false,
        TerminalHomeDispatch::Absent
    ));
    assert!(!terminal_home_dispatch_matches(
        false,
        TerminalHomeDispatch::Other
    ));
}
