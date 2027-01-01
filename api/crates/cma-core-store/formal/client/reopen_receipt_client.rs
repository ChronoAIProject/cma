use cma_core_store::agent_access_requests::owner_authority::numeral_value;
use cma_core_store::sandbox_storage::reopen_receipt::rules::*;
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

pub fn check_stored_reopen_fence(value: i64) {
    let observed = stored_reopen_fence(StoredFence::Long(value));
    let absent = stored_reopen_fence(StoredFence::Absent);
    let lower = stored_reopen_fence(StoredFence::Long(1));
    let zero = stored_reopen_fence(StoredFence::Long(0));
    let wrong = stored_reopen_fence(StoredFence::Other);
    let ghost exact = absent == Ok(None) && lower == Ok(Some(1))
        && zero is Err && wrong is Err
        && (value <= 0 ==> observed is Err)
        && (value > 0 ==> observed == Ok(Some(value as u64)));
    assert(exact); // checks stored_reopen_fence_rule with reopen_receipt_client::check_stored_reopen_fence in reopen_receipt::stored_fence_preserves_bson_width
}

pub fn check_reopen_envelope(sandbox: &str, owner: &str) {
    let key: &[u8] = &[b'a'; 64];
    let parent = ReceiptParent { sandbox, owner, revision: 9 };
    let valid = reopen_envelope(ReceiptEnvelope {
        version: 1, sandbox, owner, predecessor: 8, revision: 9,
        key, snapshot: key, result: key, accepted_at: Some(0), authorized: true,
    }, parent);
    let skipped = reopen_envelope(ReceiptEnvelope {
        version: 1, sandbox, owner, predecessor: 7, revision: 9,
        key, snapshot: key, result: key, accepted_at: Some(0), authorized: true,
    }, parent);
    let unauthorized = reopen_envelope(ReceiptEnvelope {
        version: 1, sandbox, owner, predecessor: 8, revision: 9,
        key, snapshot: key, result: key, accepted_at: Some(0), authorized: false,
    }, parent);
    let ghost exact = valid && !skipped && !unauthorized;
    assert(exact); // checks reopen_envelope_rule with reopen_receipt_client::check_reopen_envelope in reopen_receipt::receipt_envelope_fences_parent_and_revision
}

pub fn check_reopen_numbered_suffix(prefix: &[u8], operation: &[u8]) {
    let prefix_a: &[u8] = &[b'a'];
    let matched: &[u8] = &[b'a', b':', b'b', b':', b'1'];
    let foreign: &[u8] = &[b'b', b':', b'1'];
    let accepted = reopen_numbered_suffix(matched, prefix_a);
    let refused = reopen_numbered_suffix(foreign, prefix_a);
    let general = reopen_numbered_suffix(operation, prefix);
    let ghost exact = accepted == Some(4) && refused == None
        && (general matches Some(at) ==> prefix@.len() < at <= operation@.len()
            && operation@[at - 1] == b':');
    assert(exact); // checks reopen_numbered_suffix_rule with reopen_receipt_client::check_reopen_numbered_suffix in reopen_receipt::numbered_fence_uses_last_separator_after_prefix
}

pub fn check_reopen_numbered_authority(operation: &str) {
    let lease = ReceiptLease { operation, origin: 7, kind: MajorOpKind::ReviveSandbox };
    let paused = ReceiptLease { kind: MajorOpKind::PauseSandbox, ..lease };
    let accepted = reopen_numbered_authority(operation, operation, 7, Some(7), 12, 12, Some(lease));
    let refused = reopen_numbered_authority(operation, operation, 7, Some(8), 12, 12, Some(lease));
    let no_lease = reopen_numbered_authority(operation, operation, 7, None, 12, 12, None);
    let other_kind = reopen_numbered_authority(operation, operation, 7, Some(7), 12, 13, Some(paused));
    let ghost exact = accepted && !refused && !no_lease && !other_kind;
    assert(exact); // checks reopen_numbered_authority_rule with reopen_receipt_client::check_reopen_numbered_authority in reopen_receipt::numbered_receipts_require_the_original_revive_origin
}

pub fn check_reopen_historical_authority(operation: &str) {
    let history = HistoricalAuthority {
        operation, canonical: operation, generation: 7, next_authority: 8,
        receipt_revision: 12, parent_revision: 12,
    };
    let accepted = reopen_historical_authority(history, None, None, None);
    let refused = reopen_historical_authority(history, Some(7), None, None);
    let lease = ReceiptLease { operation, origin: 7, kind: MajorOpKind::ReviveSandbox };
    let shadowed = reopen_historical_authority(history, None, Some(lease), Some(operation));
    let resumed = reopen_historical_authority(history, None, Some(lease), None);
    let paused = ReceiptLease { kind: MajorOpKind::PauseSandbox, ..lease };
    let other_kind = reopen_historical_authority(history, None, Some(paused), None);
    let ghost exact = accepted && !refused && !shadowed && resumed && !other_kind;
    assert(exact); // checks reopen_historical_authority_rule with reopen_receipt_client::check_reopen_historical_authority in reopen_receipt::historical_receipts_refuse_numbered_authority
}

pub fn check_reopen_decimal() {
    let good: &[u8] = &[b'+', b'0', b'7'];
    let bad: &[u8] = &[b'0'];
    let accepted = reopen_decimal(good);
    let refused = reopen_decimal(bad);
    proof {
        assert(good@ =~= seq![b'+', b'0', b'7']);
        assert(bad@ =~= seq![b'0']);
        assert(numeral_value(seq![b'+', b'0', b'7'], 1, 3) == 7) by (compute_only);
        assert(numeral_value(seq![b'0'], 0, 1) == 0) by (compute_only);
    }
    let ghost exact = accepted == Some(7) && refused == None;
    assert(exact); // checks reopen_decimal_rule with reopen_receipt_client::check_reopen_decimal in reopen_receipt::positive_decimal_matches_unsigned_fence_bounds
}

}
