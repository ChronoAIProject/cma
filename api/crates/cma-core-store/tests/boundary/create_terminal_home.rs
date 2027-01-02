use cma_core_store::create_rollback::terminal_home::{
    terminal_detached_home, terminal_home_ack_matches, terminal_home_dispatch_matches,
    terminal_home_read, TerminalDetachedHome, TerminalDetachedStep, TerminalHomeAck,
    TerminalHomeDispatch, TerminalHomeParent, TerminalHomeRead,
};
use cma_sandbox_domain::lease::MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};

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
    let request = ("fixture-sandbox", "fixture-volume");
    let unbound = || TerminalHomeParent {
        request: &request,
        released: false,
        has_receipt: false,
        has_native_pool: false,
    };
    assert!(matches!(
        terminal_home_read(ProvisionSandbox, Some(unbound()), true),
        TerminalHomeRead::ReadAcknowledgement(original) if std::ptr::eq(original, &request)
    ));
    assert!(matches!(
        terminal_home_read(ClaimPreparedSandbox, Some(unbound()), true),
        TerminalHomeRead::CheckDispatch(original) if std::ptr::eq(original, &request)
    ));
    assert!(matches!(
        terminal_home_read::<(&str, &str)>(ProvisionSandbox, None, false),
        TerminalHomeRead::ConfirmAbsentDispatch
    ));

    let receipt = ("fixture-volume", "generation-a");
    let changed = ("fixture-volume", "generation-b");
    let same = |left: &(&str, &str), right: &(&str, &str)| left == right;
    let unreachable = |_: &(&str, &str), _: &(&str, &str)| panic!("Receipt comparison was reached");
    assert!(terminal_home_ack_matches(
        TerminalHomeAck::Accepted {
            retained: Some(&receipt),
            observed: &receipt
        },
        same,
    ));
    assert!(!terminal_home_ack_matches(
        TerminalHomeAck::Accepted {
            retained: Some(&receipt),
            observed: &changed
        },
        same,
    ));
    assert!(!terminal_home_ack_matches(
        TerminalHomeAck::Accepted {
            retained: None,
            observed: &receipt
        },
        unreachable,
    ));
    assert!(terminal_home_ack_matches(
        TerminalHomeAck::Observe,
        unreachable
    ));
    assert!(!terminal_home_ack_matches(
        TerminalHomeAck::Other {
            has_retained_receipt: false
        },
        unreachable,
    ));
    assert!(terminal_home_ack_matches(
        TerminalHomeAck::Other {
            has_retained_receipt: true
        },
        unreachable,
    ));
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
