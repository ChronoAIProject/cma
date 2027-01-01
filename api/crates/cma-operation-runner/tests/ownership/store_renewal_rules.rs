use cma_operation_runner::agent_ownership::{
    acquisition_rules::AttemptEnd,
    store_renewal_rules::{
        admitted_renewal, batch_is_complete, command_fits, lease_end_ms, lifecycle_answer,
        next_retry_delay_ms, readback_confirms_batch, readback_is_ordered, readback_proves_nothing,
        renewal_failure, renewal_window, terminal_statuses, token_joins_batch, CommitProof,
        LifecycleAnswer, RenewalEnd, RenewalWindow, TerminalStatuses,
    },
    OwnershipError, STORE_DEADLINE_MS,
};
use cma_operation_runner::ownership::{LifecycleResource, OwnerIdentity};

#[test]
fn a_batch_names_one_member_and_each_agent_once() {
    assert!(token_joins_batch("member-a", "member-a", false));
    assert!(!token_joins_batch("member-a", "member-a", true));
    assert!(!token_joins_batch("member-a", "member-b", false));
}

#[test]
fn a_batch_needs_every_owner_unchanged() {
    let named = [owner("a", 7), owner("b", 4)];
    let exact = named.map(Some);
    assert!(batch_is_complete(2, &exact, &named));
    assert!(batch_is_complete(0, &[], &[]));
    assert!(!batch_is_complete(1, &exact, &named));
    assert!(!batch_is_complete(3, &exact, &named));
    assert!(!batch_is_complete(2, &exact[..1], &named));
    assert!(!batch_is_complete(2, &[exact[0], None], &named));
    // The same number of owners with another epoch, member, protocol or Agent.
    let other_member = OwnerIdentity {
        instance_id: "member-b",
        ..named[1]
    };
    let other_protocol = OwnerIdentity {
        protocol: 1,
        ..named[1]
    };
    for changed in [owner("b", 5), other_member, other_protocol, owner("c", 4)] {
        assert!(!batch_is_complete(2, &[exact[0], Some(changed)], &named));
    }
}

#[test]
fn a_readback_needs_the_exact_owner_and_expiry() {
    let proposed = [(owner("a", 7), 900), (owner("b", 4), 900)];
    let exact = proposed.map(Some);
    assert!(readback_confirms_batch(2, &exact, &proposed));
    assert!(!readback_confirms_batch(1, &exact, &proposed));
    assert!(!readback_confirms_batch(2, &[exact[0], None], &proposed));
    // The right token with another expiry, and the right expiry with another epoch.
    for (changed, end) in [
        (owner("b", 4), 899),
        (owner("b", 4), 901),
        (owner("b", 5), 900),
    ] {
        let returned = [exact[0], Some((changed, end))];
        assert!(!readback_confirms_batch(2, &returned, &proposed));
    }
}

#[test]
fn a_renewal_without_a_permit_is_unavailable() {
    let cause = || "no permit".to_owned();
    assert_eq!(admitted_renewal(Ok(Some(7)), cause()), Ok(7));
    assert_eq!(
        admitted_renewal::<u8>(Ok(None), cause()),
        Err(OwnershipError::Unavailable(cause()))
    );
    assert_eq!(
        admitted_renewal::<u8>(Err(OwnershipError::Stale), cause()),
        Err(OwnershipError::Stale)
    );
}

fn owner(agent_id: &str, epoch: u64) -> OwnerIdentity<'_> {
    OwnerIdentity {
        agent_id,
        instance_id: "member-a",
        epoch,
        protocol: 2,
    }
}

#[test]
fn a_failed_renewal_is_recorded_under_its_cause() {
    for (end, cause) in [
        (RenewalEnd::Leased, None),
        (RenewalEnd::Unadmitted, Some("store_unavailable")),
        (RenewalEnd::Stale, Some("stale")),
        (RenewalEnd::Incompatible, Some("incompatible_protocol")),
        (RenewalEnd::Invalid, Some("invalid_record")),
        (RenewalEnd::Unavailable, Some("store_unavailable")),
        (RenewalEnd::Elapsed, Some("transaction_deadline")),
    ] {
        assert_eq!(renewal_failure(end), cause);
    }
}

#[test]
fn only_an_outbox_entry_ends_by_delivery() {
    use LifecycleResource::{Agent, Outbox, Sandbox, Workspace};
    assert_eq!(terminal_statuses(Outbox), TerminalStatuses::Delivery);
    for resource in [Agent, Sandbox, Workspace] {
        assert_eq!(terminal_statuses(resource), TerminalStatuses::Workload);
    }
}

#[test]
fn an_unknown_commit_is_read_back_behind_the_member_row() {
    assert!(readback_is_ordered(1, Some(0)));
    assert!(!readback_is_ordered(0, Some(7)));
    assert!(!readback_is_ordered(1, None));
}

#[test]
fn a_command_stays_within_its_limit() {
    assert!(command_fits(0, 0));
    assert!(command_fits(12, 12));
    assert!(!command_fits(13, 12));
}

#[test]
fn a_callers_cutoff_keeps_a_quarter_free_of_queueing() {
    let longest = STORE_DEADLINE_MS * 1_000_000;
    for (caller, total_ns, admission_ns) in [
        (None, longest, longest),
        (Some(0), 0, 0),
        (Some(7), 7, 6),
        (Some(400), 400, 300),
        (Some(u128::from(longest)), longest, longest / 4 * 3),
        (Some(u128::MAX), longest, longest / 4 * 3),
    ] {
        let window = RenewalWindow {
            total_ns,
            admission_ns,
        };
        assert_eq!(renewal_window(caller), window);
    }
}

#[test]
fn a_retry_delay_doubles_up_to_its_limit() {
    assert_eq!(next_retry_delay_ms(5, 100), 10);
    assert_eq!(next_retry_delay_ms(25, 50), 50);
    assert_eq!(next_retry_delay_ms(80, 100), 100);
    assert_eq!(next_retry_delay_ms(u64::MAX, 100), 100);
}

#[test]
fn a_lease_end_that_cannot_be_stored_is_refused() {
    assert_eq!(lease_end_ms(10, 15_000), Some(15_010));
    assert_eq!(lease_end_ms(i64::MAX - 1, 1), Some(i64::MAX));
    assert_eq!(lease_end_ms(i64::MAX, 1), None);
    assert_eq!(lease_end_ms(-1, u64::MAX), None);
}

#[test]
fn only_a_known_abort_repeats_a_lifecycle_renewal() {
    for (end, matched, live, answer) in [
        (AttemptEnd::Committed, 2, 2, LifecycleAnswer::AllRenewed),
        (
            AttemptEnd::Committed,
            1,
            2,
            LifecycleAnswer::ReadBack(CommitProof::Confirmed),
        ),
        (
            AttemptEnd::Committed,
            2,
            1,
            LifecycleAnswer::ReadBack(CommitProof::Confirmed),
        ),
        (
            AttemptEnd::Unknown("lost"),
            2,
            2,
            LifecycleAnswer::ReadBack(CommitProof::Unknown),
        ),
        (
            AttemptEnd::KnownAbort("abort"),
            2,
            2,
            LifecycleAnswer::Repeat("abort"),
        ),
        (
            AttemptEnd::Failed("down"),
            2,
            2,
            LifecycleAnswer::Unavailable("down"),
        ),
    ] {
        assert_eq!(lifecycle_answer(end, matched, live, 2), answer);
    }
    let nothing = lifecycle_answer(AttemptEnd::<()>::Committed, 0, 0, 0);
    assert_eq!(nothing, LifecycleAnswer::AllRenewed);
}

#[test]
fn an_empty_readback_after_an_unknown_commit_proves_nothing() {
    assert!(readback_proves_nothing(CommitProof::Unknown, 0));
    assert!(!readback_proves_nothing(CommitProof::Unknown, 1));
    assert!(!readback_proves_nothing(CommitProof::Confirmed, 0));
}
