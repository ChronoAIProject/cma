//! REST identity checks for answers and task delivery confirmation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("answer_deliverable_rules_spec.rs");

/// A deliverable refers to a positive answer event in its canonical wire form.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures answer_event_sequence_rule(answer@, result)))]
pub fn answer_event_sequence(answer: &[u8]) -> Option<u64> {
    if answer.len() < 7 {
        return None;
    }
    let prefix: &[u8] = &[b'e', b'v', b'e', b'n', b't', b':'];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::assert_seqs_equal!(prefix@ == seq![b'e', b'v', b'e', b'n', b't', b':']);
    }
    if !crate::entity_tag_equal(&answer[..6], prefix) {
        return None;
    }
    let digits = &answer[6..];
    if digits[0] <= b'0' || digits[0] > b'9' {
        return None;
    }
    let sequence = crate::parse_entry_timestamp(digits)?;
    if sequence == 0 {
        return None;
    }
    Some(sequence)
}

/// Confirm the original nonempty task ID only within the wire byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_task_id_rule(task@, result)))]
pub fn delivery_task_id_allowed(task: &[u8]) -> bool {
    !task.is_empty() && task.len() <= 80
}

/// Carry the original caller, observed resource context and credential, and token result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeliverableAccessFields<C, R, K, T> {
    pub caller: C,
    pub context: Option<R>,
    pub credential: Option<K>,
    pub document_token: T,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_access_fields_rule(
    caller, resource, token, result
)))]
pub fn deliverable_access_fields<C, R, K, T, E>(
    caller: C,
    resource: Option<(R, Option<K>)>,
    token: Result<T, E>,
) -> Result<DeliverableAccessFields<C, R, K, T>, E> {
    let document_token = token?;
    let (context, credential) = match resource {
        Some((context, credential)) => (Some(context), credential),
        None => (None, None),
    };
    Ok(DeliverableAccessFields {
        caller,
        context,
        credential,
        document_token,
    })
}

/// The three cache and browser privacy fields applied to every deliverable response.
pub type DeliverablePrivacyHeaders = [(&'static str, &'static str); 3];

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_privacy_headers_rule(result@)))]
pub fn deliverable_privacy_headers() -> DeliverablePrivacyHeaders {
    [
        ("cache-control", "private, no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ]
}

/// Keep a timely response. The unavailable response is generated only on timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_response_rule(observed, result)))]
pub fn deliverable_response<R, E>(observed: Result<R, E>) -> Option<R> {
    match observed {
        Ok(response) => Some(response),
        Err(_) => None,
    }
}

/// Retain the original task ID for the confirmation command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_task_identifier_rule(task, result)))]
pub fn delivery_task_identifier(task: String) -> Option<String> {
    if delivery_task_id_allowed(task.as_str().as_bytes()) {
        Some(task)
    } else {
        None
    }
}
