use cma_core_store::operation_rules::restart_pin_rules::*;

#[test]
fn restart_pin_requires_strict_server_time() {
    assert_eq!(
        pin_clock(45_000),
        Some(PinClock {
            cutoff: 41_000,
            lease_clock: "$$NOW",
            lease_comparison: "$gt",
            cutoff_comparison: "$gt",
            clock_conversion: "$toLong",
        })
    );
    assert_eq!(pin_clock(i64::MIN + 3_999), None);
    assert_eq!(pin_clock(i64::MIN + 4_000).unwrap().cutoff, i64::MIN);
}

#[test]
fn restart_pin_preserves_origin_and_clears_stream() {
    assert_eq!(pin_effect(true, None::<&u8>, None, 13), PinEffect::Create);
    assert_eq!(pin_effect(true, Some(&9), None, 13), PinEffect::Decode(&9));
    assert_eq!(pin_effect(false, Some(&9), None, 13), PinEffect::Conflict);
    assert_eq!(
        pin_effect(true, Some(&9), Some(false), 13),
        PinEffect::Conflict
    );
    assert_eq!(
        pin_effect(true, Some(&9), Some(true), 13),
        PinEffect::Confirm {
            fence: 13,
            stream: None
        }
    );
}

#[test]
fn restart_record_checks_running_before_decoding() {
    let valid = Some(true);
    let invalid = Some(false);
    for (running, acceptance, lease, source, open, ledger, step) in [
        (
            false,
            invalid,
            invalid,
            invalid,
            false,
            invalid,
            RestartRecordStep::Conflict,
        ),
        (
            true,
            None,
            None,
            None,
            false,
            None,
            RestartRecordStep::ReadAcceptance,
        ),
        (
            true,
            invalid,
            None,
            None,
            false,
            None,
            RestartRecordStep::Corrupt,
        ),
        (
            true,
            valid,
            None,
            None,
            false,
            None,
            RestartRecordStep::ReadLease,
        ),
        (
            true,
            valid,
            invalid,
            None,
            false,
            None,
            RestartRecordStep::Corrupt,
        ),
        (
            true,
            valid,
            valid,
            None,
            false,
            None,
            RestartRecordStep::CheckSource,
        ),
        (
            true,
            valid,
            valid,
            invalid,
            false,
            None,
            RestartRecordStep::Corrupt,
        ),
        (
            true,
            valid,
            valid,
            valid,
            false,
            None,
            RestartRecordStep::DecodeOpen,
        ),
        (
            true,
            valid,
            valid,
            valid,
            true,
            None,
            RestartRecordStep::CheckLedger,
        ),
        (
            true,
            valid,
            valid,
            valid,
            true,
            invalid,
            RestartRecordStep::Corrupt,
        ),
        (
            true,
            valid,
            valid,
            valid,
            true,
            valid,
            RestartRecordStep::Stored,
        ),
    ] {
        assert_eq!(
            restart_record_step(running, acceptance, lease, source, open, ledger),
            step
        );
    }
}

#[test]
fn restart_predecessor_must_qualify_the_current_acceptance() {
    let valid = Some(true);
    let invalid = Some(false);
    let present = Some(PredecessorStanding::Present);
    for (revision, stop, consumed, standing, active, expected) in [
        (None, None, None, None, None, PredecessorStep::Consistent),
        (invalid, None, None, None, None, PredecessorStep::Refused),
        (valid, None, None, None, None, PredecessorStep::ReadStop),
        (valid, invalid, None, None, None, PredecessorStep::Refused),
        (
            valid,
            valid,
            None,
            None,
            None,
            PredecessorStep::ReadConsumedOperation,
        ),
        (valid, valid, invalid, None, None, PredecessorStep::Refused),
        (
            valid,
            valid,
            valid,
            None,
            None,
            PredecessorStep::CheckStanding,
        ),
        (
            valid,
            valid,
            valid,
            Some(PredecessorStanding::Consistent),
            None,
            PredecessorStep::Consistent,
        ),
        (
            valid,
            valid,
            valid,
            Some(PredecessorStanding::Refused),
            None,
            PredecessorStep::Refused,
        ),
        (
            valid,
            valid,
            valid,
            present,
            None,
            PredecessorStep::ReadActive,
        ),
        (
            valid,
            valid,
            valid,
            present,
            invalid,
            PredecessorStep::Refused,
        ),
        (
            valid,
            valid,
            valid,
            present,
            valid,
            PredecessorStep::Consistent,
        ),
    ] {
        assert_eq!(
            predecessor_step(revision, stop, consumed, standing, active),
            expected
        );
    }
}

#[test]
fn restart_pin_binds_all_retained_coordinates() {
    let expected = PinIdentity {
        operation: "op",
        origin: 11,
        writer: 13,
        sandbox: "s",
        workspace: "w",
        agent: "a",
        conversation: Some("c"),
        effect: "effect",
    };
    let pin = StoredPin {
        operation: "op",
        write_fence: 12,
        provenance_fence: 11,
        sandbox: "s",
        workspace: Some("w"),
        slot: "a",
        conversation: "c",
        effect: "effect",
        attachment_key: "effect",
        attachment_slot: "a",
        resume: Some("c"),
        attachment_sealed: true,
        stream: None,
        payload_sha256: "digest",
        computed_sha256: Some("digest"),
    };
    assert!(pin_identity(expected, pin));
    for changed in [
        StoredPin {
            operation: "other",
            ..pin
        },
        StoredPin {
            write_fence: 10,
            ..pin
        },
        StoredPin {
            write_fence: 14,
            ..pin
        },
        StoredPin {
            provenance_fence: 12,
            ..pin
        },
        StoredPin {
            sandbox: "other",
            ..pin
        },
        StoredPin {
            workspace: None,
            ..pin
        },
        StoredPin {
            slot: "other",
            ..pin
        },
        StoredPin {
            conversation: "other",
            ..pin
        },
        StoredPin {
            effect: "other",
            ..pin
        },
        StoredPin {
            attachment_key: "other",
            ..pin
        },
        StoredPin {
            attachment_slot: "other",
            ..pin
        },
        StoredPin {
            resume: None,
            ..pin
        },
        StoredPin {
            attachment_sealed: false,
            ..pin
        },
        StoredPin {
            stream: Some(0),
            ..pin
        },
        StoredPin {
            computed_sha256: None,
            ..pin
        },
        StoredPin {
            computed_sha256: Some("other"),
            ..pin
        },
    ] {
        assert!(!pin_identity(expected, changed));
    }
}

#[test]
fn restart_pin_requires_commit_or_exact_readback() {
    let same = |stored: &u8, expected: &u8| stored == expected;
    let unneeded = |_: &u8, _: &u8| panic!("pin has no comparable postimage");
    assert_eq!(
        pin_confirmation(PinCommit::<u8>::Unchanged, &7, Some(Some(&8)), unneeded),
        PinConfirmation::Unchanged
    );
    assert_eq!(
        pin_confirmation(PinCommit::Committed(&1), &7, Some(Some(&8)), unneeded),
        PinConfirmation::Dispatch(&1)
    );
    assert_eq!(
        pin_confirmation(PinCommit::Unknown(&1), &7, None, unneeded),
        PinConfirmation::ReadMajority(&1)
    );
    assert_eq!(
        pin_confirmation(PinCommit::Unknown(&1), &7, Some(None), unneeded),
        PinConfirmation::Unconfirmed
    );
    assert_eq!(
        pin_confirmation(PinCommit::Unknown(&1), &7, Some(Some(&8)), same),
        PinConfirmation::Unconfirmed
    );
    assert_eq!(
        pin_confirmation(PinCommit::Unknown(&1), &7, Some(Some(&7)), same),
        PinConfirmation::Dispatch(&1)
    );
}

#[test]
fn restart_open_requires_exact_debt() {
    let request = RestartOpen {
        operation: "open",
        incarnation: Some(2),
        slot: "agent",
        sealed: true,
        resume: Some("conversation"),
        digest: "digest",
    };
    let debt = RestartOpenDebt {
        open: true,
        operation: "open",
        digest: "digest",
    };
    assert!(restart_open_ledger(
        "agent",
        2,
        "conversation",
        Some(request),
        1,
        Some(debt),
        false
    ));
    assert!(!restart_open_ledger(
        "agent",
        2,
        "conversation",
        Some(request),
        1,
        Some(debt),
        true
    ));
    assert!(!restart_open_ledger(
        "agent",
        2,
        "conversation",
        Some(request),
        2,
        Some(debt),
        false
    ));
    assert!(!restart_open_ledger(
        "agent",
        2,
        "conversation",
        Some(request),
        0,
        None,
        false
    ));
    assert!(restart_open_ledger(
        "agent",
        2,
        "conversation",
        None,
        0,
        None,
        true
    ));
    assert!(!restart_open_ledger(
        "agent",
        2,
        "conversation",
        None,
        1,
        Some(debt),
        false
    ));
}

#[test]
fn restart_work_entry_refuses_pending_stop() {
    assert!(restart_work_entry(true, false));
    assert!(!restart_work_entry(true, true));
    assert!(!restart_work_entry(false, false));
}

#[test]
fn restart_open_resumes_only_the_exact_conversation() {
    let request = RestartOpen {
        operation: "open",
        incarnation: Some(2),
        slot: "agent",
        sealed: true,
        resume: Some("conversation"),
        digest: "digest",
    };
    assert!(restart_open_matches(
        "agent",
        2,
        Some("conversation"),
        request
    ));
    assert!(!restart_open_matches("agent", 2, Some("changed"), request));
    assert!(!restart_open_matches("agent", 2, None, request));
    assert!(!restart_open_matches(
        "agent",
        2,
        Some("conversation"),
        RestartOpen {
            sealed: false,
            ..request
        }
    ));
}
