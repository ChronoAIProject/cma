#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const ENVELOPE_LIMIT: usize = 16 * 1024;

#[cfg(verus_keep_ghost)]
verus! {
    pub open spec fn document_body_budget(max: usize, result: Option<usize>) -> bool {
        let bytes = 6 * max as int + 16_384;
        match result {
            Some(limit) => limit as int == bytes,
            None => bytes > usize::MAX as int,
        }
    }

    pub open spec fn frame_rule(
        bytes: usize,
        document_call: bool,
        version_ok: bool,
        method_bytes: usize,
        params_ok: bool,
        id_ok: bool,
    ) -> Frame {
        let envelope_ok = document_call || bytes <= 16_384;
        let syntax_ok = version_ok && 1 <= method_bytes <= 128 && params_ok && id_ok;
        if envelope_ok && syntax_ok {
            Frame::Accepted
        } else if envelope_ok {
            Frame::InvalidRequest
        } else {
            Frame::TooLarge
        }
    }
}

/// Reserve six JSON bytes per document byte and a 16 KiB envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures document_body_budget(max_document_bytes, result)
))]
pub const fn document_request_body_limit(max_document_bytes: usize) -> Option<usize> {
    let bytes = 6 * max_document_bytes as u128 + ENVELOPE_LIMIT as u128;
    if bytes > usize::MAX as u128 {
        None
    } else {
        Some(bytes as usize)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Accepted,
    TooLarge,
    InvalidRequest,
}

/// An oversized ordinary envelope takes precedence over a malformed frame.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == frame_rule(bytes, document_call, version_ok, method_bytes, params_ok, id_ok)
))]
pub fn classify_frame(
    bytes: usize,
    document_call: bool,
    version_ok: bool,
    method_bytes: usize,
    params_ok: bool,
    id_ok: bool,
) -> Frame {
    if !document_call && bytes > ENVELOPE_LIMIT {
        return Frame::TooLarge;
    }
    if !version_ok || method_bytes == 0 || method_bytes > 128 || !params_ok || !id_ok {
        return Frame::InvalidRequest;
    }
    Frame::Accepted
}
