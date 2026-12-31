use super::*;

#[test]
fn preflight_custody() {
    let clock = 3;
    let command = 7;
    let fields = |fence, pending, holder, pending_checksum| LockFields {
        fence,
        expires_at: Some(&clock),
        holder,
        pending: Some(pending),
        strict: Some(true),
        pending_checksum,
        pending_label: Some("change"),
        pending_command: Some(&command),
        active: Some("cut"),
    };
    assert_eq!(
        plan_ledger_preflight(fields(None, true, Some(""), None)),
        Err("invalid migration lock")
    );
    assert_eq!(
        plan_ledger_preflight(fields(Some(0), true, Some(""), None)),
        Err("invalid pending effect")
    );
    assert_eq!(
        plan_ledger_preflight(fields(Some(0), false, Some(""), None)),
        Ok(PreflightPlan {
            check_activation: true,
            active: Some("cut"),
        })
    );
    assert_eq!(require_activation_receipt(Some(&clock)), Ok(()));
    assert_eq!(
        require_activation_receipt::<u8>(None),
        Err("migration activation receipt missing")
    );
    assert_eq!(check_active_checksum(Some("exact"), "exact"), Ok(()));
    assert_eq!(
        check_active_checksum(Some("foreign"), "exact"),
        Err("active migration checksum mismatch")
    );
    assert!(migration_namespace_exists(Some(48)));
    assert!(!migration_namespace_exists(Some(26)));
    assert!(!migration_namespace_exists(None));
}

#[test]
fn completion_custody() {
    assert!(matches!(
        completion_state(Some(21)),
        CompletionState::Inspect(21)
    ));
    assert!(matches!(
        completion_state::<u8>(None),
        CompletionState::NotCompleted
    ));
    assert_eq!(require_completion_link(Some(7)), Ok(7));
    assert_eq!(
        require_completion_link::<u8>(None),
        Err("migration completion drift")
    );
    assert_eq!(finish_lock_observation(Some(9)), Ok(9));
    assert_eq!(
        finish_lock_observation::<u8>(None),
        Err("migration lease lost")
    );
    assert!(effect_was_dispatched(Some(true)));
    assert!(!effect_was_dispatched(Some(false)));
    assert!(!effect_was_dispatched(None));
}

#[test]
fn write_custody() {
    assert_eq!(
        confirm_ledger_write(LedgerWrite::Renew, 0),
        Err("migration lease lost")
    );
    assert_eq!(
        confirm_ledger_write(LedgerWrite::Dispatch, 2),
        Err("migration dispatch fence lost")
    );
    assert_eq!(
        confirm_ledger_write(LedgerWrite::Acknowledge, 0),
        Err("migration effect acknowledgement fence lost")
    );
    assert_eq!(
        confirm_ledger_write(LedgerWrite::FinishAttempt, 0),
        Err("migration attempt changed")
    );
    assert_eq!(confirm_ledger_write(LedgerWrite::Acknowledge, 1), Ok(()));
    assert_eq!(
        plan_ledger_finish(true, false),
        FinishPlan {
            outcome: "completed",
            clear_holder: true,
            require_idle: true,
            insert_completion: true,
        }
    );
    assert_eq!(
        plan_ledger_finish(true, true),
        FinishPlan {
            outcome: "completed",
            clear_holder: true,
            require_idle: true,
            insert_completion: false,
        }
    );
    assert_eq!(
        plan_ledger_finish(false, false),
        FinishPlan {
            outcome: "failed",
            clear_holder: false,
            require_idle: false,
            insert_completion: false,
        }
    );
    let lease = || ActiveLease {
        migration: "cut",
        checksum: "definition",
        holder: "attempt:current",
        fence: 11,
    };
    let filter = ledger_lease_selector("service", lease());
    assert_eq!(
        (
            filter.service,
            filter.migration,
            filter.checksum,
            filter.holder,
            filter.fence
        ),
        ("service", "cut", "definition", "attempt:current", 11)
    );
    let receipt = ledger_receipt("service", lease());
    assert_eq!(
        (
            receipt.service,
            receipt.migration,
            receipt.checksum,
            receipt.attempt,
            receipt.fence
        ),
        ("service", "cut", "definition", "attempt:current", 11)
    );
    let dispatch = ledger_dispatch("digest", "change", &23u8);
    assert_eq!(
        (dispatch.digest, dispatch.label, *dispatch.command),
        ("digest", "change", 23)
    );
    let steps = ledger_acknowledgement_steps("attempt:current", 11, "digest", "applied");
    assert!(matches!(
        steps,
        [
            AcknowledgeLedger::Clear {
                pending_checksum: "digest"
            },
            AcknowledgeLedger::Record {
                attempt: "attempt:current",
                fence: 11,
                digest: "digest",
                outcome: "applied"
            },
        ]
    ));
}

#[test]
fn claim_custody() {
    let legacy = fresh_claim(true, "attempt:legacy");
    assert_eq!(
        (legacy.legacy, legacy.followup, legacy.attempt),
        (true, false, "attempt:legacy")
    );
    let strict = fresh_claim(false, "attempt:strict");
    assert_eq!(
        (strict.legacy, strict.followup, strict.attempt),
        (false, false, "attempt:strict")
    );
    let replay = followup_claim("attempt:followup");
    assert_eq!(
        (replay.legacy, replay.followup, replay.attempt),
        (false, true, "attempt:followup")
    );
}
