//! What an Agent may ask for when it needs another service.
use super::AgentAccessProposal;
use crate::task_experience::selection::names_listed_once;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("proposal_spec.rs");

// Rule — A request key has 1 to 128 ASCII letters, digits or the marks `-`, `_`, `.` and `:`.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures proposal_key_rule(key@, valid)))]
pub fn proposal_key_valid(key: &str) -> bool {
    let bytes = key.as_bytes();
    1 <= bytes.len()
        && bytes.len() <= 128
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == proposal_key_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b':'),
        )
}

// Rule — A retried request is named by `aar_` and 64 lowercase hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retry_identifier_rule(id@, valid)))]
pub fn retry_identifier_valid(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() != 68
        || bytes[0] != b'a'
        || bytes[1] != b'a'
        || bytes[2] != b'r'
        || bytes[3] != b'_'
    {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            4 <= index <= bytes@.len() == 68,
            bytes@ == vstd::utf8::encode_utf8(id@),
            forall|i: int| 4 <= i < index ==> lowercase_digit(#[trigger] bytes@[i]),
        decreases bytes@.len() - index,
    ))]
    while index < bytes.len() {
        if !matches!(bytes[index], b'0'..=b'9' | b'a'..=b'f') {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!lowercase_digit(bytes@[index as int])); }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A reason has visible text, at most 2,048 bytes, and no control character except a line break or a tab.
#[allow(clippy::needless_as_bytes, reason = "Verify the UTF-8 byte bound")]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures proposal_reason_rule(reason@, valid)))]
pub fn proposal_reason_valid(reason: &str) -> bool {
    nonblank(reason)
        && reason.as_bytes().len() <= 2048
        && !reason.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(refused: bool => ensures refused == refused_in_reason(scalar)))]
            |scalar: char| {
                matches!(scalar, '\0'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}'..='\u{9f}')
            },
        )
}

// Rule — A proposal names 1 to 32 valid services once each, a valid key and reason, and a valid earlier request if it retries one.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures access_proposal_rule(*proposal, valid)))]
pub fn access_proposal_valid(proposal: &AgentAccessProposal) -> bool {
    let retry = match &proposal.retry_of {
        Some(id) => retry_identifier_valid(id.as_str()),
        None => true,
    };
    crate::validate_access_services(proposal.services.as_slice(), ()).is_ok()
        && retry
        && proposal_key_valid(proposal.request_key.as_str())
        && proposal_reason_valid(proposal.reason.as_str())
        && names_listed_once(proposal.services.as_slice())
}
