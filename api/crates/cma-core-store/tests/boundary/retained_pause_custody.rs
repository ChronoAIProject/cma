use cma_core_store::retained_pause_custody::{
    historical_pause_custody, pause_binding_custody, pause_digest, HistoricalPause, PauseBinding,
    PauseCustody, PauseDigestShape, PauseEvidence, PauseReceipt,
};
use cma_operation_runner::workspace::displacement::WorkspaceRuntimePin;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

const DIGEST: &str = "0123456789ABCDEF0123456789abcdef0123456789ABCDEF0123456789abcdef";
const PAUSE: PauseEvidence<'_> = PauseEvidence {
    operation: "pause",
    fence: 17,
    terminal_digest: DIGEST,
    receipt_digest: DIGEST,
    generation: 5,
    boot: "boot-old",
};
const BINDING: PauseBinding<'_> = PauseBinding {
    generation: Some(5),
    boot: Some("boot-old"),
};
const PIN: WorkspaceRuntimePin<'_> = WorkspaceRuntimePin {
    sandbox_id: "sbx",
    runtime_id: "runtime",
    generation: 5,
    boot_id: "boot-old",
    home_identity: "home",
};

#[test]
fn pause_digest_accepts_both_hex_cases_at_exact_width() {
    use PauseDigestShape::{Exact, NotHex, WrongWidth};
    assert_eq!(pause_digest(DIGEST.as_bytes()), Exact);
    assert_eq!(pause_digest(&[b'a'; 63]), WrongWidth);
    assert_eq!(pause_digest(&[b'G'; 64]), NotHex);
    assert_eq!(pause_digest("é".repeat(32).as_bytes()), NotHex);
}

#[test]
fn recorded_binding_refuses_before_digest_and_requires_exact_readback() {
    use PauseCustody::{Accepted, ReadReceipt, Refused};
    use PauseReceipt::{Observed, Unread};

    assert_eq!(
        pause_binding_custody(PAUSE, Some(BINDING), true, Unread),
        ReadReceipt
    );
    assert_eq!(
        pause_binding_custody(PAUSE, None, true, Observed(Some(DIGEST))),
        Refused
    );
    for binding in [
        PauseBinding {
            generation: Some(6),
            ..BINDING
        },
        PauseBinding {
            boot: None,
            ..BINDING
        },
    ] {
        assert_eq!(
            pause_binding_custody(PAUSE, Some(binding), true, Unread),
            Refused
        );
    }
    let unrecorded = PauseEvidence {
        terminal_digest: "bad",
        ..PAUSE
    };
    assert_eq!(
        pause_binding_custody(unrecorded, Some(BINDING), true, Unread),
        Refused
    );
    assert_eq!(
        pause_binding_custody(unrecorded, Some(BINDING), false, Unread),
        ReadReceipt
    );
    assert_eq!(
        pause_binding_custody(PAUSE, Some(BINDING), true, Observed(None)),
        Refused
    );
    assert_eq!(
        pause_binding_custody(PAUSE, Some(BINDING), true, Observed(Some("other"))),
        Refused
    );
    assert_eq!(
        pause_binding_custody(PAUSE, Some(BINDING), true, Observed(Some(DIGEST))),
        Accepted
    );
}

#[test]
fn historical_pause_reads_only_after_lease_and_admits_only_complete_pin() {
    use PauseCustody::{Accepted, ReadReceipt, Refused};
    use PauseReceipt::{Observed, Unread};

    let history = HistoricalPause {
        previous: (
            MajorOpKind::PauseSandbox,
            OpExecPhase::Executing,
            "pause",
            17,
        ),
        original: BINDING,
        pinned: PIN,
        paused: PIN,
        successor_home: "home",
    };
    let revive = ("revive", 18);
    assert_eq!(
        historical_pause_custody(PAUSE, revive, None, Unread),
        Accepted
    );
    assert_eq!(
        historical_pause_custody(PAUSE, ("pause", 18), None, Unread),
        Refused
    );
    assert_eq!(
        historical_pause_custody(PAUSE, ("revive", 17), Some(history), Unread),
        ReadReceipt
    );
    assert_eq!(
        historical_pause_custody(PAUSE, ("revive", 17), Some(history), Observed(Some(DIGEST))),
        Refused
    );
    let wrong_lease = HistoricalPause {
        previous: (
            MajorOpKind::PauseSandbox,
            OpExecPhase::FencingRollback,
            "pause",
            17,
        ),
        ..history
    };
    assert_eq!(
        historical_pause_custody(PAUSE, revive, Some(wrong_lease), Unread),
        Refused
    );
    let wrong_boot = HistoricalPause {
        original: PauseBinding {
            boot: Some("boot-new"),
            ..BINDING
        },
        ..history
    };
    assert_eq!(
        historical_pause_custody(PAUSE, revive, Some(wrong_boot), Unread),
        Refused
    );
    let wrong_pin = HistoricalPause {
        paused: WorkspaceRuntimePin {
            runtime_id: "other-runtime",
            ..PIN
        },
        ..history
    };
    let wrong_home = HistoricalPause {
        successor_home: "foreign",
        ..history
    };
    for foreign in [wrong_pin, wrong_home] {
        assert_eq!(
            historical_pause_custody(PAUSE, revive, Some(foreign), Observed(Some(DIGEST))),
            Refused
        );
    }
    assert_eq!(
        historical_pause_custody(PAUSE, revive, Some(history), Observed(None)),
        Refused
    );
    assert_eq!(
        historical_pause_custody(PAUSE, revive, Some(history), Observed(Some(DIGEST))),
        Accepted
    );
}

#[test]
fn pause_receipt_digest_distinguishes_unread_failed_and_changed() {
    use cma_core_store::retained_pause_custody::observation::{
        pause_receipt_custody, PauseReceiptSubject,
    };
    use PauseCustody::{Accepted, ReadReceipt, Refused};

    let binding = PauseReceiptSubject::Binding(Some(BINDING), true);
    let history = HistoricalPause {
        previous: (
            MajorOpKind::PauseSandbox,
            OpExecPhase::Executing,
            "pause",
            17,
        ),
        original: BINDING,
        pinned: PIN,
        paused: PIN,
        successor_home: "home",
    };
    let historical = PauseReceiptSubject::Historical(("revive", 18), history);
    for subject in [binding, historical] {
        assert_eq!(
            pause_receipt_custody::<&str>(PAUSE, subject, None),
            ReadReceipt
        );
        assert_eq!(
            pause_receipt_custody(PAUSE, subject, Some(Err("serialization"))),
            Refused
        );
        assert_eq!(
            pause_receipt_custody::<&str>(PAUSE, subject, Some(Ok("wrong"))),
            Refused
        );
        assert_eq!(
            pause_receipt_custody::<&str>(PAUSE, subject, Some(Ok(DIGEST))),
            Accepted
        );
    }
    let absent = PauseReceiptSubject::Binding(None, true);
    assert_eq!(pause_receipt_custody::<&str>(PAUSE, absent, None), Refused);
    let tied = PauseReceiptSubject::Historical(("revive", 17), history);
    assert_eq!(
        pause_receipt_custody::<&str>(PAUSE, tied, None),
        ReadReceipt
    );
    assert_eq!(
        pause_receipt_custody::<&str>(PAUSE, tied, Some(Ok(DIGEST))),
        Refused
    );
}
