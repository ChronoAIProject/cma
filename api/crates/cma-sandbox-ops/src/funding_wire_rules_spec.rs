verus! {
pub open spec fn producer_payload_fits_rule(existing: usize, appended: usize, result: bool) -> bool {
    result == (existing as int + appended as int <= 524288)
}
pub open spec fn producer_retry_after_rule(delay: Option<u64>, result: u64) -> bool {
    if delay.is_none() { result == 30 } else { result >= 1 && result >= delay.unwrap() && (result == 1 || result == delay.unwrap()) }
}
pub open spec fn producer_response_class_rule(status: u16, quote: bool, code: Option<&str>, envelope_number: bool, message: Option<&str>, result: ProducerResponseClass) -> bool {
    let success = 200 <= status <= 299;
    let missing_provider = code.is_some() && code.unwrap()@ == "billing_provider_unavailable"@;
    let dependency = status == 402 && (missing_provider || code.is_some() && code.unwrap()@ == "billing_not_configured"@);
    let excluded = quote && status == 402 && missing_provider && envelope_number && message.is_some()
        && (message.unwrap()@ == "Billing provider unavailable: CMA paid admission is disabled"@
            || message.unwrap()@ == "Billing provider unavailable: Sandbox owner is outside the billing rollout"@);
    let unfunded = (status == 402 || status == 409) && !dependency;
    let invalid = status == 400 || status == 401 || status == 403 || status == 413 || status == 415 || status == 422;
    match result {
        ProducerResponseClass::Success => success,
        ProducerResponseClass::NotEnrolled => excluded,
        ProducerResponseClass::NotFound => status == 404,
        ProducerResponseClass::RateLimited => status == 429,
        ProducerResponseClass::DependencyUnavailable => dependency && !excluded,
        ProducerResponseClass::Unfunded => unfunded,
        ProducerResponseClass::Invalid => invalid,
        ProducerResponseClass::Retryable => !(success || excluded || status == 404 || status == 429 || dependency || unfunded || invalid),
    }
}
pub open spec fn producer_uuid_byte(index: int, byte: u8) -> bool {
    if index == 8 || index == 13 || index == 18 || index == 23 {
        byte == b'-'
    } else {
        b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
    }
}
pub open spec fn producer_identity_rule(text: &[u8], result: bool) -> bool {
    result == (text@.len() == 36 && text@[14] == b'4'
        && forall|i: int| 0 <= i < 36 ==> producer_uuid_byte(i, #[trigger] text@[i]))
}
pub open spec fn producer_integer_rule(value: Option<u64>, result: Option<u64>) -> bool {
    if value.is_some() && value.unwrap() <= i64::MAX as u64 { result == value } else { result.is_none() }
}
pub open spec fn producer_allocation_rule(cpu: u32, memory: u32, result: bool) -> bool {
    !result == (cpu == 0 && memory == 0)
}
pub open spec fn producer_evidence_ack_rule(accepted: bool, window: bool, owner: bool, sandbox: bool, generation: bool, result: bool) -> bool {
    result == (accepted && window && owner && sandbox && generation)
}
pub open spec fn producer_evidence_identity_rule(
    reply: FundingEvidenceReply<'_>, requested: FundingWindowIdentity<'_>, result: bool,
) -> bool {
    result <==> match (reply.accepted, reply.window, reply.owner, reply.sandbox, reply.generation) {
        (Some(true), Some(window), Some(owner), Some(sandbox), Some(generation)) =>
            (window@, owner@, sandbox@, generation)
                == (requested.window@, requested.owner@, requested.sandbox@, requested.generation),
        _ => false,
    }
}
pub open spec fn producer_refresh_allowed_rule(status: u16, result: bool) -> bool {
    !result <==> status < 401 || status > 401
}
pub open spec fn evidence_page_complete_rule(has_cursor: bool, events: usize, result: bool) -> bool {
    !result == (has_cursor && events < 10_000)
}
}
