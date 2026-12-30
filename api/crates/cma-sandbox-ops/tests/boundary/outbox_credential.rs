use cma_sandbox_ops::outbox_credential_rules::*;

#[test]
fn credential_gate_rule() {
    assert_eq!(
        credential_gate(true, false, false),
        ReauthorizationGate::Hold
    );
    assert_eq!(
        credential_gate(false, true, true),
        ReauthorizationGate::Qualify
    );
    assert_eq!(
        credential_gate(false, true, false),
        ReauthorizationGate::Original
    );
}

#[test]
fn credential_grant_rule() {
    assert_eq!(
        credential_grant(true, true, true, false, false),
        GrantDisposition::Send
    );
    assert_eq!(
        credential_grant(true, true, false, true, false),
        GrantDisposition::Readmit
    );
    assert_eq!(
        credential_grant(false, true, true, true, true),
        GrantDisposition::Hold
    );
}

#[test]
fn credential_receipt_rule() {
    assert_eq!(
        credential_receipt(true, true, true, false, true, 1),
        ReceiptDisposition::Verified
    );
    assert_eq!(
        credential_receipt(true, true, true, true, false, 0),
        ReceiptDisposition::ProofUnavailable
    );
    assert_eq!(
        credential_receipt(true, false, true, true, false, 0),
        ReceiptDisposition::AuthorityMismatch
    );
}

#[test]
fn credential_quiesce_at_rule() {
    assert_eq!(credential_quiesce_at(100, 20), 120);
    assert_eq!(credential_quiesce_at(i64::MAX, 1), i64::MAX);
    assert_eq!(credential_quiesce_at(i64::MIN, -1), i64::MIN);
}

#[test]
fn credential_mint_listing_rule() {
    assert_eq!(
        credential_mint_listing(0, Some((None, 20)), Some(100)),
        MintListingDecision::Defer {
            due: 120,
            anchor: Some(100)
        }
    );
    assert_eq!(
        credential_mint_listing(0, Some((Some(100), 20)), Some(119)),
        MintListingDecision::Defer {
            due: 120,
            anchor: None
        }
    );
    assert_eq!(
        credential_mint_listing(0, Some((Some(100), 20)), Some(120)),
        MintListingDecision::Watch
    );
    assert_eq!(
        credential_mint_listing(1, Some((None, 20)), Some(100)),
        MintListingDecision::Settle
    );
}

#[test]
fn credential_merge_deferral_rule() {
    assert_eq!(
        credential_merge_deferral(Some((10, Some(1))), 20, Some(2)),
        (20, Some(1))
    );
    assert_eq!(
        credential_merge_deferral(Some((30, None)), 20, Some(2)),
        (30, Some(2))
    );
}

#[test]
fn credential_http_refusal_rule() {
    assert_eq!(
        credential_http_refusal(Some(401)),
        HttpRefusal::Reauthorization
    );
    for status in [None, Some(408), Some(429), Some(500), Some(599)] {
        assert_eq!(credential_http_refusal(status), HttpRefusal::Unavailable);
    }
    for status in [403, 404, 499, 600] {
        assert_eq!(
            credential_http_refusal(Some(status)),
            HttpRefusal::AuthorityMismatch
        );
    }
}

#[test]
fn credential_delete_replay_rule() {
    assert!(credential_delete_replay(404, false));
    assert!(credential_delete_replay(409, true));
    assert!(!credential_delete_replay(409, false));
    assert!(!credential_delete_replay(401, true));
}

#[test]
fn credential_watch_backoff_rule() {
    assert_eq!(
        [0, 1, 2, 3, 4, 5, u64::MAX].map(credential_watch_backoff),
        [15_000, 30_000, 60_000, 120_000, 300_000, 600_000, 600_000]
    );
}
