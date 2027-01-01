//! The page of due rows and the time of a claim.

use cma_sandbox_ops::outbox_claim_rules::*;

#[test]
fn a_page_asks_only_known_shards_and_a_bounded_number() {
    assert_eq!(outbox_page(&[0, 1023], 1024, 32), OutboxPage::Read);
    assert_eq!(outbox_page(&[1023], 1024, 1), OutboxPage::Read);
    // An unknown shard wins over the size, wherever it stands.
    for shards in [&[1024_u16][..], &[1024, 1], &[1, 1024]] {
        for limit in [0, 1, 33] {
            assert_eq!(outbox_page(shards, 1024, limit), OutboxPage::UnknownShard);
        }
    }
    assert_eq!(outbox_page(&[1], 1024, 33), OutboxPage::TooLarge);
    assert_eq!(outbox_page(&[], 1024, 33), OutboxPage::TooLarge);
    assert_eq!(outbox_page(&[1], 1024, 0), OutboxPage::Empty);
    assert_eq!(outbox_page(&[], 1024, 8), OutboxPage::Empty);
}

#[test]
fn only_a_due_row_is_claimed_for_some_time() {
    assert!(claim_admitted(10, 11, 10));
    assert!(claim_admitted(10, 11, 9));
    assert!(!claim_admitted(10, 10, 10));
    assert!(!claim_admitted(10, 11, 11));
}

#[test]
fn the_next_attempt_lies_ahead() {
    assert!(retry_due(10, 11));
    assert!(!retry_due(10, 10));
    assert!(!retry_due(10, 9));
}
