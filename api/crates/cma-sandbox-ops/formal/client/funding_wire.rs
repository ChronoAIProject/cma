use cma_sandbox_ops::funding_wire_rules::*;

verus! {
pub fn check_producer_payload_fits_rule(existing: usize, appended: usize) {
    let accepted = producer_payload_fits(existing, appended);
    assert(accepted ==> existing as int + appended as int <= 524288);
    let accepted = producer_payload_fits(524287, 1);
    assert(accepted);
    let refused = producer_payload_fits(524288, 1);
    assert(!refused); // checks producer_payload_fits_rule with check_producer_payload_fits_rule in funding_wire::producer_payload_fits_rule
}
pub fn check_producer_retry_after_rule(delay: Option<u64>) {
    let seconds = producer_retry_after(delay);
    assert(seconds >= 1);
    let default = producer_retry_after(None);
    assert(default == 30);
    let zero = producer_retry_after(Some(0));
    assert(zero == 1); // checks producer_retry_after_rule with check_producer_retry_after_rule in funding_wire::producer_retry_after_rule
}
pub fn check_producer_response_class_rule(status: u16, quote: bool, code: Option<&str>, envelope: bool, message: Option<&str>) {
    let classified = producer_response_class(status, quote, code, envelope, message);
    assert(classified is NotEnrolled ==> quote && status == 402 && envelope
        && code.is_some() && code.unwrap()@ == "billing_provider_unavailable"@);
    let message = "Billing provider unavailable: CMA paid admission is disabled";
    let allowed = producer_response_class(402, true, Some("billing_provider_unavailable"), true, Some(message));
    assert(allowed is NotEnrolled);
    let refused = producer_response_class(402, false, Some("billing_provider_unavailable"), true, Some(message));
    assert(refused is DependencyUnavailable); // checks producer_response_class_rule with check_producer_response_class_rule in funding_wire::producer_response_class_rule
}
pub fn check_producer_identity_rule(text: &[u8]) {
    let accepted = producer_identity(text);
    assert(accepted ==> text@.len() == 36 && text@[14] == b'4');
    let valid = &[b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'-', b'a', b'a', b'a', b'a', b'-', b'4', b'a', b'a', b'a', b'-', b'8', b'a', b'a', b'a', b'-', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a'];
    assert(valid@.len() == 36 && valid@[14] == b'4');
    assert(forall|i: int| 0 <= i < 36 ==> #[trigger] valid@[i] ==
        (if i == 8 || i == 13 || i == 18 || i == 23 { b'-' }
         else if i == 14 { b'4' } else if i == 19 { b'8' } else { b'a' }));
    let accepted = producer_identity(valid);
    assert(accepted);
    let wrong = &[b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'-', b'a', b'a', b'a', b'a', b'-', b'1', b'a', b'a', b'a', b'-', b'8', b'a', b'a', b'a', b'-', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a', b'a'];
    assert(wrong@.len() == 36 && wrong@[14] == b'1');
    let refused = producer_identity(wrong);
    assert(!refused); // checks producer_identity_rule with check_producer_identity_rule in funding_wire::producer_identity_rule
}
pub fn check_producer_integer_rule(value: Option<u64>) {
    let result = producer_integer(value);
    assert(result.is_some() ==> result == value && result.unwrap() <= i64::MAX as u64);
    let accepted = producer_integer(Some(i64::MAX as u64));
    assert(accepted == Some(i64::MAX as u64));
    let refused = producer_integer(Some(i64::MAX as u64 + 1));
    assert(refused.is_none()); // checks producer_integer_rule with check_producer_integer_rule in funding_wire::producer_integer_rule
}
pub fn check_producer_allocation_rule(cpu: u32, memory: u32) {
    let running = producer_allocation(cpu, memory);
    assert(!running ==> cpu == 0 && memory == 0);
    let running = producer_allocation(0, 1);
    assert(running); // checks producer_allocation_rule with check_producer_allocation_rule in funding_wire::producer_allocation_rule
    let stopped = producer_allocation(0, 0);
    assert(!stopped);
}
pub fn check_producer_evidence_ack_rule(accepted: bool, window: bool, owner: bool, sandbox: bool, generation: bool) {
    let result = producer_evidence_ack(accepted, window, owner, sandbox, generation);
    assert(result ==> accepted && window && owner && sandbox && generation);
    let accepted = producer_evidence_ack(true, true, true, true, true);
    assert(accepted);
    let foreign_generation = producer_evidence_ack(true, true, true, true, false);
    assert(!foreign_generation); // checks producer_evidence_ack_rule with check_producer_evidence_ack_rule in funding_wire::producer_evidence_ack_rule
}
pub fn check_producer_evidence_identity_rule() {
    let reply = FundingEvidenceReply {
        accepted: Some(true),
        window: Some("window"),
        owner: Some("owner"),
        sandbox: Some("sandbox"),
        generation: Some(9),
    };
    let exact = producer_evidence_identity(reply, FundingWindowIdentity {
        window: "window", owner: "owner", sandbox: "sandbox", generation: 9,
    });
    assert(exact);
    let stale = producer_evidence_identity(
        FundingEvidenceReply {
            accepted: Some(true),
            window: Some("window"),
            owner: Some("owner"),
            sandbox: Some("sandbox"),
            generation: Some(8),
        },
        FundingWindowIdentity { window: "window", owner: "owner", sandbox: "sandbox", generation: 9 },
    );
    assert(!stale); // checks producer_evidence_identity_rule with check_producer_evidence_identity_rule in funding_wire::producer_evidence_identity_rule
    let missing = producer_evidence_identity(
        FundingEvidenceReply {
            accepted: Some(true),
            window: Some("window"),
            owner: None,
            sandbox: Some("sandbox"),
            generation: Some(9),
        },
        FundingWindowIdentity { window: "window", owner: "owner", sandbox: "sandbox", generation: 9 },
    );
    assert(!missing);
}
pub fn check_producer_refresh_allowed_rule() {
    let unauthorized = producer_refresh_allowed(401);
    assert(unauthorized);
    let forbidden = producer_refresh_allowed(403);
    assert(!forbidden); // checks producer_refresh_allowed_rule with check_producer_refresh_allowed_rule in funding_wire::producer_refresh_allowed_rule
    let already_charged = producer_refresh_allowed(409);
    assert(!already_charged);
}
pub fn check_evidence_page_complete_rule(cursor: bool, events: usize) {
    let complete = evidence_page_complete(cursor, events);
    assert(!complete ==> cursor && events < 10_000);
    let complete = evidence_page_complete(true, 10_000);
    assert(complete);
    let incomplete = evidence_page_complete(true, 9_999);
    assert(!incomplete); // checks evidence_page_complete_rule with check_evidence_page_complete_rule in funding_wire::evidence_page_complete_rule
}
}
