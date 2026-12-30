//! Plan protected upstream response release and exact HTTP header forwarding.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("upstream_policy_spec.rs");

use crate::enforcement::{exact_bytes, guarded_chunk, proxy_header};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SOURCE_AUTHORITY_HEADER: &str = "x-cma-github-source-authority";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamChunk<'a> {
    Refuse,
    Finish,
    AwaitMore,
    Emit {
        prefix: &'a [u8],
        remainder: &'a [u8],
    },
}

/// Split precisely the available prefix from the bytes retained for the next read.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures upstream_chunk_plan_rule(pending@, credential@, ended, plan)))]
pub fn plan_upstream_chunk<'a>(
    pending: &'a [u8],
    credential: &[u8],
    ended: bool,
) -> UpstreamChunk<'a> {
    match guarded_chunk(pending, credential, ended) {
        None => UpstreamChunk::Refuse,
        Some(0) if ended => UpstreamChunk::Finish,
        Some(0) => UpstreamChunk::AwaitMore,
        Some(emit) => {
            let (prefix, remainder) = pending.split_at(emit);
            UpstreamChunk::Emit { prefix, remainder }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamRequestHeader<'a> {
    Copy,
    Omit,
    FinalEncoding { name: &'a str, value: &'a str },
}

/// After the last input header, force literal identity encoding.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures upstream_request_header_rule(name, plan)))]
pub fn plan_upstream_request_header(name: Option<&[u8]>) -> UpstreamRequestHeader<'static> {
    #[cfg(verus_keep_ghost)]
    proof! {
        reveal_strlit("x-cma-github-source-authority");
        assert(SOURCE_AUTHORITY_HEADER@ =~= "x-cma-github-source-authority"@);
    }
    match name {
        None => UpstreamRequestHeader::FinalEncoding {
            name: "accept-encoding",
            value: "identity",
        },
        Some(name)
            if !proxy_header(name).0 && !exact_bytes(name, SOURCE_AUTHORITY_HEADER.as_bytes()) =>
        {
            UpstreamRequestHeader::Copy
        }
        Some(_) => UpstreamRequestHeader::Omit,
    }
}

/// The forwarded response excludes the hop-by-hop fields and Content-Length.
#[cfg_attr(verus_keep_ghost, verus_spec(keep => ensures upstream_response_header_rule(name@, keep)))]
pub fn keep_upstream_response_header(name: &[u8]) -> bool {
    !proxy_header(name).1 && !exact_bytes(name, b"content-length")
}
