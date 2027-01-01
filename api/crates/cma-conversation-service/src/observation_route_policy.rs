//! Request shape rules for the existing observation relay.

use crate::file_write::route_literal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_route_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const RESPONSE_PREFIX: &str = "/api/v2/responses/";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const AGENT_PREFIX: &str = "/api/v2/agents/";

// Rule — Find the first separator at or after the supplied byte offset.
#[cfg_attr(verus_keep_ghost, verus_spec(separator => ensures observation_separator_rule(path, start, separator)))]
pub fn observation_separator(path: &[u8], start: usize) -> Option<usize> {
    if start >= path.len() {
        return None;
    }
    let mut at = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= at <= path.len(),
            forall|i: int| start <= i < at ==> #[trigger] path@[i] != 47,
        decreases path.len() - at,
    ))]
    while at < path.len() {
        if path[at] == b'/' {
            return Some(at);
        }
        at += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationResponseRead {
    Snapshot,
    Events,
    Output,
    Other,
}

// Rule — A response read includes one nonempty response component and at most its exact events or output leaf.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures observation_response_read_rule(path, route)))]
pub fn observation_response_read(path: &[u8]) -> ObservationResponseRead {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("/events");
        is_ascii_spec_bytes("/events");
        reveal_strlit("/output");
        is_ascii_spec_bytes("/output");
    }
    let start = RESPONSE_PREFIX.len();
    if path.len() <= start || !route_literal(path, RESPONSE_PREFIX.as_bytes(), 0) {
        return ObservationResponseRead::Other;
    }
    let Some(separator) = observation_separator(path, start) else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |leaf: Seq<u8>| leaf.len() > 0 && leaf[0] == 47
                implies !#[trigger] observation_path_leaf(path@, RESPONSE_PREFIX.spec_bytes(), leaf, 1) by {
                if observation_path_leaf(path@, RESPONSE_PREFIX.spec_bytes(), leaf, 1) {
                    let at = path@.len() - leaf.len();
                    assert(path@[at] == 47);
                    assert(path@[at] != 47);
                }
            }
        }
        return ObservationResponseRead::Snapshot;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |leaf: Seq<u8>| leaf.len() > 0 && leaf[0] == 47
            implies (#[trigger] observation_path_leaf(path@, RESPONSE_PREFIX.spec_bytes(), leaf, 1)
                <==> (RESPONSE_PREFIX.spec_bytes().len() + 1 <= separator
                    && separator + leaf.len() == path@.len()
                    && same_fragment(path@, leaf, separator as int))) by {
            if observation_path_leaf(path@, RESPONSE_PREFIX.spec_bytes(), leaf, 1) {
                let at = path@.len() - leaf.len();
                assert(path@[at] == 47);
                if at < separator {
                    assert(path@[at] != 47);
                } else if at > separator {
                    assert(path@[separator as int] != 47);
                }
            }
        }
    }
    if separator == start {
        return ObservationResponseRead::Other;
    }
    let suffix = path.len() - separator;
    if suffix == 7 && route_literal(path, "/events".as_bytes(), separator) {
        ObservationResponseRead::Events
    } else if suffix == 7 && route_literal(path, "/output".as_bytes(), separator) {
        ObservationResponseRead::Output
    } else {
        ObservationResponseRead::Other
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationAgentLeaf {
    Events,
    Responses,
    Other,
}

// Rule — The mounted Agent path has one component and the exact events or responses leaf.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures observation_agent_leaf_rule(path, route)))]
pub fn observation_agent_leaf(path: &[u8]) -> ObservationAgentLeaf {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("/events");
        is_ascii_spec_bytes("/events");
        reveal_strlit("/responses");
        is_ascii_spec_bytes("/responses");
    }
    if !route_literal(path, AGENT_PREFIX.as_bytes(), 0) {
        return ObservationAgentLeaf::Other;
    }
    let Some(separator) = observation_separator(path, AGENT_PREFIX.len()) else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |leaf: Seq<u8>| leaf.len() > 0 && leaf[0] == 47
                implies !#[trigger] observation_path_leaf(path@, AGENT_PREFIX.spec_bytes(), leaf, 0) by {
                if observation_path_leaf(path@, AGENT_PREFIX.spec_bytes(), leaf, 0) {
                    let at = path@.len() - leaf.len();
                    assert(path@[at] == 47);
                    assert(path@[at] != 47);
                }
            }
        }
        return ObservationAgentLeaf::Other;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |leaf: Seq<u8>| leaf.len() > 0 && leaf[0] == 47
            implies (#[trigger] observation_path_leaf(path@, AGENT_PREFIX.spec_bytes(), leaf, 0)
                <==> (AGENT_PREFIX.spec_bytes().len() + 0 <= separator
                    && separator + leaf.len() == path@.len()
                    && same_fragment(path@, leaf, separator as int))) by {
            if observation_path_leaf(path@, AGENT_PREFIX.spec_bytes(), leaf, 0) {
                let at = path@.len() - leaf.len();
                assert(path@[at] == 47);
                if at < separator {
                    assert(path@[at] != 47);
                } else if at > separator {
                    assert(path@[separator as int] != 47);
                }
            }
        }
    }
    let suffix = path.len() - separator;
    if suffix == 7 && route_literal(path, "/events".as_bytes(), separator) {
        ObservationAgentLeaf::Events
    } else if suffix == 10 && route_literal(path, "/responses".as_bytes(), separator) {
        ObservationAgentLeaf::Responses
    } else {
        ObservationAgentLeaf::Other
    }
}

// Rule — The resolved request names an Agent using 1 to 256 bytes from the existing ASCII alphabet.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures observation_agent_id_rule(id, valid)))]
pub fn observation_agent_id(id: &[u8]) -> bool {
    if id.is_empty() || id.len() > 256 {
        return false;
    }
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= id.len() <= 256, offset <= id.len(),
            forall|i: int| 0 <= i < offset ==> observation_agent_byte(#[trigger] id@[i]),
        decreases id.len() - offset,
    ))]
    while offset < id.len() {
        let byte = id[offset];
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')) {
            return false;
        }
        offset += 1;
    }
    true
}

// Rule — Only existing GET reads and eligible POST submissions enter observation custody.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures observation_eligible_rule(method, path, binding, eligible)))]
pub fn observation_eligible(method: &str, path: &[u8], binding: bool) -> bool {
    if method == "GET" {
        (path.len() == "/api/v1/agui/events".len() && route_literal(path, "/api/v1/agui/events".as_bytes(), 0))
            || matches!(observation_agent_leaf(path), ObservationAgentLeaf::Events)
            || !matches!(
                observation_response_read(path),
                ObservationResponseRead::Other
            )
    } else if method == "POST" {
        (path.len() == "/api/v1/agui/run".len() && route_literal(path, "/api/v1/agui/run".as_bytes(), 0))
            || (!binding
                && ((path.len() == "/api/v2/responses".len() && route_literal(path, "/api/v2/responses".as_bytes(), 0))
                    || matches!(
                        observation_agent_leaf(path),
                        ObservationAgentLeaf::Responses
                    )))
    } else {
        false
    }
}

// Rule — A peer-free GET of one exact Responses snapshot permits durable fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(fallback => ensures observation_snapshot_fallback_rule(method, path, peer_proof, fallback)))]
pub fn observation_snapshot_fallback(method: &str, path: &[u8], peer_proof: bool) -> bool {
    method == "GET"
        && !peer_proof
        && matches!(
            observation_response_read(path),
            ObservationResponseRead::Snapshot
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const RESPONSES_ROOT: &str = "/api/v2/responses";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const RESPONSES_SUFFIX: &str = "/responses";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const EVENTS_SUFFIX: &str = "/events";

// Rule — The existing Responses family uses the Responses prefix or a responses suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures observation_response_surface_rule(path, selected)))]
pub fn observation_response_surface(path: &[u8]) -> bool {
    route_literal(path, RESPONSES_ROOT.as_bytes(), 0)
        || (path.len() >= RESPONSES_SUFFIX.len()
            && route_literal(path, RESPONSES_SUFFIX.as_bytes(), path.len() - RESPONSES_SUFFIX.len()))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationAgentSource {
    ResponsesBody,
    AgentResponses,
    AguiBody,
    AguiQuery,
    AgentEvents,
}

// Rule — Select the exact original source of the Agent before decoding its representation.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures observation_agent_source_rule(method, path, source)))]
pub fn observation_agent_source(method: &str, path: &[u8]) -> ObservationAgentSource {
    if path.len() == RESPONSES_ROOT.len() && route_literal(path, RESPONSES_ROOT.as_bytes(), 0) {
        ObservationAgentSource::ResponsesBody
    } else if method == "POST"
        && path.len() >= RESPONSES_SUFFIX.len()
        && route_literal(path, RESPONSES_SUFFIX.as_bytes(), path.len() - RESPONSES_SUFFIX.len())
    {
        ObservationAgentSource::AgentResponses
    } else if path.len() == "/api/v1/agui/run".len() && route_literal(path, "/api/v1/agui/run".as_bytes(), 0) {
        ObservationAgentSource::AguiBody
    } else if path.len() == "/api/v1/agui/events".len() && route_literal(path, "/api/v1/agui/events".as_bytes(), 0) {
        ObservationAgentSource::AguiQuery
    } else {
        ObservationAgentSource::AgentEvents
    }
}

// Rule — Read the sole decoded thread only when there is exactly one.
#[cfg_attr(verus_keep_ghost, verus_spec(thread => ensures observation_thread_id_rule(threads, thread)))]
pub fn observation_thread_id<T>(threads: &[T]) -> Option<&T> {
    if threads.len() == 1 {
        Some(&threads[0])
    } else {
        None
    }
}

// Rule — The relay reserves no incoming body bytes for GET and the installed limit for other methods.
#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures observation_body_limit_rule(method, installed, limit)))]
pub fn observation_body_limit(method: &str, installed: usize) -> usize {
    if method == "GET" {
        0
    } else {
        installed
    }
}

// Rule — Only GET on the existing events suffix transfers the held stream authorization.
#[cfg_attr(verus_keep_ghost, verus_spec(transfer => ensures observation_transfer_authority_rule(method, path, transfer)))]
pub fn observation_transfer_authority(method: &str, path: &[u8]) -> bool {
    method == "GET"
        && path.len() >= EVENTS_SUFFIX.len()
        && route_literal(path, EVENTS_SUFFIX.as_bytes(), path.len() - EVENTS_SUFFIX.len())
}

// Rule — The Responses route requires an independently observed caller before opening custody.
#[cfg_attr(verus_keep_ghost, verus_spec(refuse => ensures observation_requires_caller_rule(path, caller, refuse)))]
pub fn observation_requires_caller(path: &[u8], caller: bool) -> bool {
    !caller && observation_response_surface(path)
}

// Rule — Only a Responses GET uses the specific read authorization refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(specific => ensures observation_specific_read_error_rule(method, path, specific)))]
pub fn observation_specific_read_error(method: &str, path: &[u8]) -> bool {
    method == "GET" && observation_response_surface(path)
}

// Rule — On the public route a personal Responses POST follows the command ledger locally.
#[cfg_attr(verus_keep_ghost, verus_spec(durable =>
    requires observation_personal_candidate(method, path) ==> read_personal.requires(()),
    ensures observation_personal_submit_rule(method, path, read_personal, durable)
))]
pub fn observation_personal_submit(
    method: &str,
    path: &[u8],
    read_personal: impl FnOnce() -> bool,
) -> bool {
    method == "POST" && observation_response_surface(path) && read_personal()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationResolvedAgent<T> {
    Agent(T),
    PublicHandler,
    Malformed,
}

// Rule — Preserve the decoded Agent. A decoding refusal falls through only on the existing v2 prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures observation_resolved_agent_rule(&decoded, path, &target)))]
pub fn observation_resolved_agent<T, Error>(
    decoded: Result<T, Error>,
    path: &[u8],
) -> ObservationResolvedAgent<T> {
    match decoded {
        Ok(id) => ObservationResolvedAgent::Agent(id),
        Err(_) if route_literal(path, "/api/v2/".as_bytes(), 0) => ObservationResolvedAgent::PublicHandler,
        Err(_) => ObservationResolvedAgent::Malformed,
    }
}
