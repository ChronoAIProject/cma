//! Qualification of prepaid producer replies without authenticated transport.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("funding_wire_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PROVIDER_RESPONSE_BYTES: usize = 512 * 1024;

// Rule — The complete outbound JSON or accumulated response cannot exceed 512 KiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_payload_fits_rule(existing, appended, result)))]
pub fn producer_payload_fits(existing: usize, appended: usize) -> bool {
    existing.saturating_add(appended) <= MAX_PROVIDER_RESPONSE_BYTES
}

// Rule — Absent retry guidance means thirty seconds, and any valid guidance waits at least one second.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_retry_after_rule(delay, result)))]
pub fn producer_retry_after(delay: Option<u64>) -> u64 {
    match delay {
        Some(value) => value.max(1),
        None => 30,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProducerResponseClass {
    Success,
    NotEnrolled,
    NotFound,
    RateLimited,
    DependencyUnavailable,
    Unfunded,
    Invalid,
    Retryable,
}

// Rule — An explicit money-free exclusion requires the complete known quote refusal; all other errors retain their original failure class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_response_class_rule(status, quote, code, envelope_number, message, result)))]
#[allow(clippy::manual_range_contains)]
pub fn producer_response_class(
    status: u16,
    quote: bool,
    code: Option<&str>,
    envelope_number: bool,
    message: Option<&str>,
) -> ProducerResponseClass {
    if 200 <= status && status <= 299 {
        return ProducerResponseClass::Success;
    }
    if quote
        && status == 402
        && code == Some("billing_provider_unavailable")
        && envelope_number
        && (message == Some("Billing provider unavailable: CMA paid admission is disabled")
            || message
                == Some(
                    "Billing provider unavailable: Sandbox owner is outside the billing rollout",
                ))
    {
        return ProducerResponseClass::NotEnrolled;
    }
    match status {
        404 => ProducerResponseClass::NotFound,
        429 => ProducerResponseClass::RateLimited,
        402 if code == Some("billing_provider_unavailable")
            || code == Some("billing_not_configured") =>
        {
            ProducerResponseClass::DependencyUnavailable
        }
        402 | 409 => ProducerResponseClass::Unfunded,
        400 | 401 | 403 | 413 | 415 | 422 => ProducerResponseClass::Invalid,
        _ => ProducerResponseClass::Retryable,
    }
}

// UUID group widths and version nibble: RFC 9562 sections 4 and 4.2; uuid::Uuid::get_version_num reads the version independently of the variant.
// Rule — A producer identity is the canonical lowercase hyphenated UUID spelling with version nibble four.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_identity_rule(text, result)))]
#[allow(clippy::manual_is_ascii_check, clippy::manual_range_contains)]
pub fn producer_identity(text: &[u8]) -> bool {
    if text.len() != 36 || text[14] != b'4' {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        text.len() == 36,
        0 <= index <= 36,
        text@[14] == b'4',
        forall|i: int| 0 <= i < index ==> producer_uuid_byte(i, #[trigger] text@[i]),
        decreases 36 - index,
    ))]
    while index < 36 {
        let byte = text[index];
        let hyphen = index == 8 || index == 13 || index == 18 || index == 23;
        if hyphen {
            if byte != b'-' {
                return false;
            }
        } else if !((b'0' <= byte && byte <= b'9') || (b'a' <= byte && byte <= b'f')) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A producer integer must be present and fit the durable signed integer width.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_integer_rule(value, result)))]
pub fn producer_integer(value: Option<u64>) -> Option<u64> {
    match value {
        Some(n) if n <= i64::MAX as u64 => Some(n),
        _ => None,
    }
}

// Rule — A returned allocation is running if and only if its compute or memory quantity is nonzero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_allocation_rule(cpu, memory, result)))]
pub fn producer_allocation(cpu: u32, memory: u32) -> bool {
    cpu > 0 || memory > 0
}

// Rule — Evidence acknowledgement requires acceptance and the exact funded window, owner, Sandbox and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_evidence_ack_rule(accepted, window, owner, sandbox, generation, result)))]
pub fn producer_evidence_ack(
    accepted: bool,
    window: bool,
    owner: bool,
    sandbox: bool,
    generation: bool,
) -> bool {
    accepted && window && owner && sandbox && generation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FundingEvidenceReply<'a> {
    pub accepted: Option<bool>,
    pub window: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FundingWindowIdentity<'a> {
    pub window: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
}

// Rule — Acknowledge evidence only when the producer accepts the exact requested funded window and runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_evidence_identity_rule(reply, requested, result)))]
pub fn producer_evidence_identity(
    reply: FundingEvidenceReply<'_>,
    requested: FundingWindowIdentity<'_>,
) -> bool {
    producer_evidence_ack(
        reply.accepted == Some(true),
        reply.window == Some(requested.window),
        reply.owner == Some(requested.owner),
        reply.sandbox == Some(requested.sandbox),
        reply.generation == Some(requested.generation),
    )
}

// HTTP Semantics, RFC 9110 §15.5.2, defines 401 Unauthorized.
// Rule — Only an unauthorized first response calls the credential refresh port.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_refresh_allowed_rule(status, result)))]
pub fn producer_refresh_allowed(status: u16) -> bool {
    status == 401
}

// Rule — Bounded evidence backfill stops after the current page when there is no next cursor or at least ten thousand events.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evidence_page_complete_rule(has_cursor, events, result)))]
pub fn evidence_page_complete(has_cursor: bool, events: usize) -> bool {
    !has_cursor || events >= 10_000
}
