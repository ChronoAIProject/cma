//! Bind the source command lookup to the original published Agent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CandidateKey<'a, Command> {
    pub origin: Command,
    pub agent: &'a str,
}

// Rule — A retained turn origin selects that exact command under the Agent that published it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures published_response_candidate(origin, agent, result)))]
pub fn candidate_key<'a, Command>(
    origin: Option<Command>,
    agent: &'a str,
) -> Option<CandidateKey<'a, Command>> {
    match origin {
        Some(origin) => Some(CandidateKey { origin, agent }),
        None => None,
    }
}
