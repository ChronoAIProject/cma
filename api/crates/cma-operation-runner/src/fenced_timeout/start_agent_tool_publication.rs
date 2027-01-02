//! Decisions on the original numbered Open and stored tool publication.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("start_agent_tool_publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberedToolRead<'a> {
    ReadOptions,
    ReadDigest,
    Setup(Option<&'a str>),
    Publication(Option<&'a str>),
    Refuse,
}

/// Rule — Numbered access reads the live options before the request digest
/// and binds the selected conversation to the exact Agent phase.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    requires numbered_options_comparable(requested_options, options, equal),
    ensures numbered_tool_read_result(status, requested_options, options, equal,
        digest, requested, confirmed, setup, next),
))]
pub fn numbered_tool_read<'a, 'opts, Options, Eq>(
    status: Option<AgentStatus>,
    requested_options: &'opts Options,
    options: Option<&'opts Options>,
    equal: Eq,
    digest: Option<bool>,
    requested: Option<&'a str>,
    confirmed: Option<&'a str>,
    setup: bool,
) -> NumberedToolRead<'a>
where
    Eq: FnOnce(&'opts Options, &'opts Options) -> bool,
{
    use NumberedToolRead::*;
    let Some(status) = status else {
        return Refuse;
    };
    let Some(options) = options else {
        return ReadOptions;
    };
    if !equal(requested_options, options) {
        return Refuse;
    }
    match digest {
        None => return ReadDigest,
        Some(false) => return Refuse,
        Some(true) => {}
    }
    let conversation = if matches!(status, AgentStatus::Starting) {
        requested
    } else {
        match requested {
            Some(_) => requested,
            None => confirmed,
        }
    };
    if setup {
        Setup(conversation)
    } else {
        Publication(conversation)
    }
}

/// Rule — A tool confirmation requires an Agent. A supplied conversation may
/// be absent from the Agent only before the caller requires publication.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures tool_agent_conversation_result(observed, requested, published, allowed),
))]
pub fn tool_agent_conversation(
    observed: Option<Option<&str>>,
    requested: Option<&str>,
    published: bool,
) -> bool {
    match (observed, requested) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(None), Some(_)) => !published,
        (Some(Some(live)), Some(requested)) => live == requested,
    }
}
