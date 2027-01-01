use cma_core_store::agent_commands::worker_writes::rules::{
    claims_observed_interrupt, interrupt_batch, lease_write, next_claimable, parent_fence,
    selects_observed, BatchRefusal, ClaimChange, CommandPosition, LeaseWrite, ParentFence,
    QueuedRow,
};

const READY: QueuedRow = QueuedRow {
    before_restart: false,
    holds_messages: false,
    message: true,
    ready: true,
};
const CONTROL: QueuedRow = QueuedRow {
    message: false,
    ..READY
};
const HELD: QueuedRow = QueuedRow {
    holds_messages: true,
    ready: false,
    ..READY
};

#[test]
fn a_held_message_keeps_back_every_later_message() {
    assert_eq!(next_claimable(&[]), None);
    assert_eq!(next_claimable(&[READY, CONTROL]), Some(0));
    assert_eq!(next_claimable(&[HELD, READY]), None);
    assert_eq!(next_claimable(&[HELD, READY, CONTROL, READY]), Some(2));
    assert_eq!(next_claimable(&[CONTROL, HELD]), Some(0));
    // A ready row that itself holds the order is kept back as well.
    let holding = QueuedRow {
        holds_messages: true,
        ..READY
    };
    assert_eq!(next_claimable(&[holding]), None);
    let unready = QueuedRow {
        ready: false,
        ..CONTROL
    };
    assert_eq!(next_claimable(&[unready, READY]), Some(1));
}

#[test]
fn a_row_from_before_the_restart_is_neither_taken_nor_holds_the_order() {
    let old = QueuedRow {
        before_restart: true,
        ..READY
    };
    let old_held = QueuedRow {
        before_restart: true,
        ..HELD
    };
    assert_eq!(next_claimable(&[old]), None);
    assert_eq!(next_claimable(&[old, READY]), Some(1));
    assert_eq!(next_claimable(&[old_held, READY]), Some(1));
}

#[test]
fn only_the_observed_command_and_revision_are_taken() {
    let at = |id, revision| CommandPosition { id, revision };
    assert!(selects_observed(None, at("first", 4)));
    assert!(selects_observed(Some(at("first", 4)), at("first", 4)));
    assert!(!selects_observed(Some(at("other", 4)), at("first", 4)));
    assert!(!selects_observed(Some(at("first", 3)), at("first", 4)));
    assert!(!selects_observed(Some(at("first", 5)), at("first", 4)));
}

#[test]
fn an_inline_claim_needs_the_unchanged_live_interrupt() {
    let claims = |current, interrupt, expired| {
        claims_observed_interrupt(&current, &7, PartialEq::eq, interrupt, expired)
    };
    assert!(claims(7, true, false));
    assert!(!claims(8, true, false));
    assert!(!claims(7, false, false));
    assert!(!claims(7, true, true));
}

#[test]
fn a_renewal_never_shortens_and_the_others_clear() {
    let renew = |expiry, retained| {
        lease_write(ClaimChange::Renew {
            expires_at: "later",
            expiry,
            retained,
        })
    };
    for (expiry, retained) in [
        (Some(6), Some(5)),
        (Some(5), Some(5)),
        (Some(1), None),
        (None, None),
    ] {
        assert_eq!(renew(expiry, retained), Some(LeaseWrite::Extend("later")));
    }
    for expiry in [Some(4), None] {
        assert_eq!(renew(expiry, Some(5)), None);
    }
    for change in [ClaimChange::<&str>::Release, ClaimChange::Reject] {
        assert_eq!(lease_write(change), Some(LeaseWrite::Clear));
    }
}

#[test]
fn only_a_present_parent_can_lose_its_fence() {
    assert_eq!(parent_fence(false, None, None), ParentFence::Held);
    assert_eq!(parent_fence(true, None, None), ParentFence::Write);
    assert_eq!(parent_fence(true, Some(1), None), ParentFence::Held);
    for unmatched in [0, 2] {
        let fence = |parent| parent_fence(true, Some(unmatched), parent);
        assert_eq!(fence(None), ParentFence::Find);
        assert_eq!(fence(Some(true)), ParentFence::Lost);
        assert_eq!(fence(Some(false)), ParentFence::Held);
    }
}

#[test]
fn a_batch_needs_both_rows_before_its_audit() {
    assert_eq!(interrupt_batch(Some(1), Some(1), true), Ok(()));
    assert_eq!(
        interrupt_batch(Some(1), Some(1), false),
        Err(BatchRefusal::Corrupt)
    );
    for (command, lane) in [
        (None, Some(1)),
        (Some(0), Some(1)),
        (Some(2), Some(1)),
        (Some(1), None),
        (Some(1), Some(0)),
        (Some(1), Some(2)),
    ] {
        for audited in [true, false] {
            assert_eq!(
                interrupt_batch(command, lane, audited),
                Err(BatchRefusal::Conflict)
            );
        }
    }
}
