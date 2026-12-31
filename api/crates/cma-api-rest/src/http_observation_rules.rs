//! HTTP observation decisions for the public resource interface.

use crate::lower_hex_bytes;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("http_observation_rules_spec.rs");

/// Preserve the bounded HTTP method labels used by request metrics.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures http_observation_method_rule(method, label)))]
pub fn http_observation_method(method: &str) -> &'static str {
    if method == "GET" {
        "GET"
    } else if method == "POST" {
        "POST"
    } else if method == "PUT" {
        "PUT"
    } else if method == "PATCH" {
        "PATCH"
    } else if method == "DELETE" {
        "DELETE"
    } else if method == "HEAD" {
        "HEAD"
    } else if method == "OPTIONS" {
        "OPTIONS"
    } else {
        "OTHER"
    }
}

/// Observe only a GET on the retained event context route.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retained_context_route_rule(method, route, allowed)))]
pub fn retained_context_route(method: &str, route: &str) -> bool {
    method == "GET"
        && route == "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/events/{event_id}"
}

/// Select offered correlation bytes only for a single exact lowercase hexadecimal value.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures diagnostic_correlation_rule(first, second, selected)))]
pub fn diagnostic_correlation<'a>(
    first: Option<&'a [u8]>,
    second: Option<&[u8]>,
) -> Option<&'a [u8]> {
    match first {
        Some(bytes) if lower_hex_bytes(bytes, 32) && second.is_none() => Some(bytes),
        _ => None,
    }
}

/// Use the original correlation only when its header is valid and unique.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures diagnostic_attempt_rule(first, second, plan)))]
pub fn diagnostic_attempt<'a>(
    first: Option<&'a [u8]>,
    second: Option<&[u8]>,
) -> (Option<&'a [u8]>, &'static str) {
    let selected = diagnostic_correlation(first, second);
    let label = if selected.is_some() {
        "propagated"
    } else if first.is_some() {
        "invalid"
    } else {
        "absent"
    };
    (selected, label)
}

/// Classify both retained-context phases and select the pre-handler time anchor.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures context_phase_outcomes_rule(entered, now, status, plan)))]
pub fn context_phase_outcomes<'a, T>(
    entered: Option<&'a T>,
    now: &'a T,
    status: Option<u16>,
) -> (&'static str, &'static str, &'a T) {
    let (pre_handler, anchor) = match entered {
        Some(entry) => ("completed", entry),
        None if status.is_some() => ("refused", now),
        None => ("cancelled", now),
    };
    let headers = if status.is_some() {
        "completed"
    } else {
        "cancelled"
    };
    (pre_handler, headers, anchor)
}

/// Keep the exact API request hash for diagnostics when it is 64 ASCII hex bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures diagnostic_request_hash_rule(hash, label)))]
pub fn diagnostic_request_hash(hash: &str) -> &str {
    let bytes = hash.as_bytes();
    if bytes.len() != 64 {
        return "none";
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == vstd::utf8::encode_utf8(hash@),
            bytes.len() == 64,
            index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> diagnostic_hex_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_hexdigit() {
            return "none";
        }
        index += 1;
    }
    hash
}

/// Resolve the manager diagnostic switch with installed policy taking precedence.
#[cfg_attr(verus_keep_ghost, verus_spec(enabled => ensures context_diagnostics_enabled_rule(policy, local, enabled)))]
pub fn context_diagnostics_enabled(policy: Option<Option<bool>>, local: Option<bool>) -> bool {
    match policy {
        Some(Some(enabled)) => enabled,
        Some(None) => false,
        None => matches!(local, Some(true)),
    }
}

/// Recognize the exact event-stream token in the first Content-Type field.
#[cfg_attr(verus_keep_ghost, verus_spec(sse =>
    ensures http_event_stream_content_type_rule(header@, sse)
))]
pub fn http_event_stream_content_type(header: &[u8]) -> bool {
    let target: &[u8] = &[
        b't', b'e', b'x', b't', b'/', b'e', b'v', b'e', b'n', b't', b'-',
        b's', b't', b'r', b'e', b'a', b'm',
    ];
    let trimmed = crate::trim_ows_start(header);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost start = header@.len() - trimmed@.len();
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(target@ =~= http_event_stream_token());
        assert forall|a: int, b: int| #[trigger] http_event_stream_bounds(header@, a, b)
            implies a == start by {
            assert(header@[a] == b't');
            assert(!crate::ows(header@[a]));
            if a < start {
                let leading = header@.subrange(0, start);
                assert(crate::all_ows(leading));
                assert(leading[a] == header@[a]);
                assert(crate::ows(leading[a]));
            } else if start < a {
                let leading = header@.take(a);
                assert(!crate::ows(header@[start]));
                assert(crate::all_ows(leading));
                assert(leading[start] == header@[start]);
                assert(crate::ows(leading[start]));
            }
        }
    }
    if trimmed.len() < target.len()
        || !crate::entity_tag_equal(&trimmed[..target.len()], target)
    {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|a: int, b: int| #[trigger] http_event_stream_bounds(header@, a, b)
                implies false by {
                assert(a == start);
                assert(trimmed@.take(target.len() as int) =~= header@.subrange(a, a + target.len() as int));
            }
        }
        return false;
    }
    let remaining = &trimmed[target.len()..];
    let delimiter = crate::trim_ows_start(remaining);
    let sse = delimiter.is_empty() || delimiter[0] == b';';
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let end = header@.len() - delimiter@.len();
        let token_end = start + target@.len();
        assert(remaining@ =~= header@.skip(token_end as int));
        assert(delimiter@ =~= header@.skip(end as int));
        assert(remaining@.len() - delimiter@.len() == end - token_end);
        let spacing = remaining@.subrange(0, end - token_end as int);
        assert(crate::all_ows(spacing));
        assert forall|i: int| token_end <= i < end implies crate::ows(#[trigger] header@[i]) by {
            assert(spacing[i - token_end] == header@[i]);
            assert(crate::ows(spacing[i - token_end]));
        }
        assert(header@.subrange(start, token_end as int) =~= target@);
        if sse {
            assert(http_event_stream_bounds(header@, start, end));
        } else {
            assert(end < header@.len());
            assert(header@[end] != b';' && !crate::ows(header@[end]));
            assert forall|a: int, b: int| #[trigger] http_event_stream_bounds(header@, a, b)
                implies false by {
                assert(a == start);
                if b < end {
                    assert(crate::ows(header@[b]));
                    assert(header@[b] == b';');
                } else if end < b {
                    assert(crate::ows(header@[end]));
                }
            }
        }
    }
    sse
}

/// Derive both HTTP observations from the decoded content type and actual status.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures http_event_stream_observation_rule(header, status, plan)))]
pub fn http_event_stream_observation(header: Option<&[u8]>, status: u16) -> (bool, bool) {
    let sse = match header {
        Some(header) => http_event_stream_content_type(header),
        None => false,
    };
    // RFC 9110 section 15.3 defines the 2xx successful status class.
    (sse, sse && (200..=299).contains(&status))
}

/// Actual body disposition, supplied only by the existing HTTP body observer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BodyEnd {
    Eof,
    Error,
    Dropped,
}

/// Metric actions for one terminal body observation, in their emission order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpBodyEffect {
    ContractClosed,
    BodyClosed,
    BodyLifetime,
    SseClosed,
}

/// Give the disposition label and effects once per observed response body.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures http_body_finish_plan_rule(
    finished, end, contract_observed, sse, plan
)))]
pub fn http_body_finish_plan(
    finished: bool,
    end: BodyEnd,
    contract_observed: bool,
    sse: bool,
) -> Option<(&'static str, [Option<HttpBodyEffect>; 4])> {
    if finished {
        return None;
    }
    let label = match end {
        BodyEnd::Eof => "eof",
        BodyEnd::Error => "error",
        BodyEnd::Dropped => "dropped",
    };
    let contract = if contract_observed {
        Some(HttpBodyEffect::ContractClosed)
    } else {
        None
    };
    let stream = if sse {
        Some(HttpBodyEffect::SseClosed)
    } else {
        None
    };
    Some((
        label,
        [
            contract,
            Some(HttpBodyEffect::BodyClosed),
            Some(HttpBodyEffect::BodyLifetime),
            stream,
        ],
    ))
}

/// Facts from the underlying HTTP body poll and, for data frames, the byte length.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HttpBodyPoll {
    Pending,
    Frame { bytes: Option<usize> },
    Error,
    Exhausted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpBodyPollAction {
    Wait,
    CheckEnd,
    FinishEof,
    FinishError,
}

/// Count any data frame before observing whether its underlying body ended.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures http_body_poll_rule(observed, plan)))]
pub fn http_body_poll(observed: HttpBodyPoll) -> (Option<usize>, HttpBodyPollAction) {
    match observed {
        HttpBodyPoll::Pending => (None, HttpBodyPollAction::Wait),
        HttpBodyPoll::Frame { bytes } => (bytes, HttpBodyPollAction::CheckEnd),
        HttpBodyPoll::Error => (None, HttpBodyPollAction::FinishError),
        HttpBodyPoll::Exhausted => (None, HttpBodyPollAction::FinishEof),
    }
}

/// Act on an end-of-stream signal from construction or a successful frame.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures http_body_end_signal_rule(ended, result)))]
pub fn http_body_end_signal(ended: bool) -> Option<BodyEnd> {
    if ended {
        Some(BodyEnd::Eof)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpAttemptEffect {
    Classify,
    ReleaseInFlight,
    CountCancellation,
    ObserveCancellationTime,
}

/// Classify every attempt and record cancellation only before a response.
#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures http_attempt_finish_rule(responded, effects)))]
pub fn http_attempt_finish(responded: bool) -> [Option<HttpAttemptEffect>; 4] {
    let (cancellation, time) = if responded {
        (None, None)
    } else {
        (
            Some(HttpAttemptEffect::CountCancellation),
            Some(HttpAttemptEffect::ObserveCancellationTime),
        )
    };
    [
        Some(HttpAttemptEffect::Classify),
        Some(HttpAttemptEffect::ReleaseInFlight),
        cancellation,
        time,
    ]
}
