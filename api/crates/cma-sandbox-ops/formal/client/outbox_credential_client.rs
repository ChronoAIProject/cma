use cma_sandbox_ops::outbox_credential_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_credential_gate_rule(parked: bool, admitted: bool, recovery: bool) {
    let action = credential_gate(parked, admitted, recovery);
    assert(action is Qualify ==> recovery);
    let resume = credential_gate(false, true, true);
    assert(resume is Qualify);
    let blocked = credential_gate(true, false, false);
    assert(blocked is Hold); // checks credential_gate_rule with outbox_credential_client::check_credential_gate_rule in outbox_credential::credential_gate_rule
}

pub fn check_credential_grant_rule(scope: bool, admitted: bool, exact: bool, replacement: bool, initial: bool) {
    let action = credential_grant(scope, admitted, exact, replacement, initial);
    assert(action is Send ==> scope && admitted && exact);
    let initial = credential_grant(true, false, false, false, true);
    assert(initial is Readmit);
    let successor = credential_grant(true, true, false, true, false);
    assert(successor is Readmit); // checks credential_grant_rule with outbox_credential_client::check_credential_grant_rule in outbox_credential::credential_grant_rule
    let admitted = credential_grant(true, true, true, false, false);
    assert(admitted is Send);
    let other_scope = credential_grant(false, true, true, true, true);
    assert(other_scope is Hold);
}

pub fn check_credential_receipt_rule(provider: bool, owner: bool, key: bool, pending: bool, valid_id: bool, revision: u64) {
    let action = credential_receipt(provider, owner, key, pending, valid_id, revision);
    assert(action is Verified ==> provider && owner && key && !pending && valid_id && revision > 0);
    let verified = credential_receipt(true, true, true, false, true, 1);
    assert(verified is Verified);
    let pending = credential_receipt(true, true, true, true, false, 0);
    assert(pending is ProofUnavailable);
    let foreign = credential_receipt(true, false, true, true, false, 0);
    assert(foreign is AuthorityMismatch); // checks credential_receipt_rule with outbox_credential_client::check_credential_receipt_rule in outbox_credential::credential_receipt_rule
}

pub fn check_credential_quiesce_at_rule(anchor: i64, window: i64) {
    let due = credential_quiesce_at(anchor, window);
    assert(window >= 0 ==> due >= anchor);
    let normal = credential_quiesce_at(100, 20);
    assert(normal == 120);
    let low = credential_quiesce_at(i64::MIN, -1);
    assert(low == i64::MIN);
    let capped = credential_quiesce_at(i64::MAX - 2, 3);
    assert(capped == i64::MAX); // checks credential_quiesce_at_rule with outbox_credential_client::check_credential_quiesce_at_rule in outbox_credential::credential_quiesce_at_rule
}

pub fn check_credential_mint_listing_rule() {
    let late = credential_mint_listing(0, Some((Some(0i64), 20)), Some(20));
    assert(late is Watch);
    let empty = credential_mint_listing(0, Some((None, 20)), Some(100));
    assert(match empty { MintListingDecision::Defer { due, anchor } => due == 120 && anchor == Some(100i64), _ => false }); // checks credential_mint_listing_rule with outbox_credential_client::check_credential_mint_listing_rule in outbox_credential::credential_mint_listing_rule
    let revoked = credential_mint_listing(1, Some((None, 20)), Some(100));
    assert(revoked is Settle);
}

pub fn check_credential_merge_deferral_rule(prior: Option<(i64, Option<i64>)>, due: i64, anchor: Option<i64>) {
    let merged = credential_merge_deferral(prior, due, anchor);
    assert(merged.0 >= due);
    let first = credential_merge_deferral(None, 20, Some(1));
    assert(first == (20i64, Some(1i64)));
    let competing = credential_merge_deferral(Some((10, Some(1))), 20, Some(2));
    assert(competing == (20i64, Some(1i64))); // checks credential_merge_deferral_rule with outbox_credential_client::check_credential_merge_deferral_rule in outbox_credential::credential_merge_deferral_rule
}

pub fn check_credential_http_refusal_rule(status: Option<u16>) {
    let action = credential_http_refusal(status);
    assert(action is Reauthorization ==> status == Some(401u16));
    let reauth = credential_http_refusal(Some(401));
    assert(reauth is Reauthorization);
    let unavailable = credential_http_refusal(Some(429));
    assert(unavailable is Unavailable);
    let forbidden = credential_http_refusal(Some(403));
    assert(forbidden is AuthorityMismatch); // checks credential_http_refusal_rule with outbox_credential_client::check_credential_http_refusal_rule in outbox_credential::credential_http_refusal_rule
}

pub fn check_credential_delete_replay_rule() {
    let key = credential_delete_replay(409, true);
    assert(key);
    let mint = credential_delete_replay(409, false);
    assert(!mint); // checks credential_delete_replay_rule with outbox_credential_client::check_credential_delete_replay_rule in outbox_credential::credential_delete_replay_rule
}

pub fn check_credential_watch_backoff_rule(attempts: u64) {
    let delay = credential_watch_backoff(attempts);
    assert(15_000 <= delay <= 600_000);
    let first = credential_watch_backoff(0);
    assert(first == 15_000);
    let cap = credential_watch_backoff(u64::MAX);
    assert(cap == 600_000); // checks credential_watch_backoff_rule with outbox_credential_client::check_credential_watch_backoff_rule in outbox_credential::credential_watch_backoff_rule
}
}
