//! Decide which Agent a request may take over, and what the reuse writes.
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Who requests an Agent, as far as a reuse asks for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReuseOrigin {
    Trigger,
    Profile,
    Other,
}

/// How a request takes over an Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReuseMode {
    /// The request itself asks for a reuse.
    Requested,
    /// A Trigger takes a prepared Agent that nobody has used yet.
    Prepared,
    /// A Workspace profile finds its place filled by the Agent of a Trigger.
    Filled,
}

// Rule — A request for a reuse is one from any origin. Without that wish a Trigger may take only a prepared Agent and a Workspace profile only the Agent in its place, and every other request gets a new Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures reuse_mode_rule(requested, origin, mode)))]
pub fn reuse_mode(requested: bool, origin: ReuseOrigin) -> Option<ReuseMode> {
    if requested {
        return Some(ReuseMode::Requested);
    }
    match origin {
        ReuseOrigin::Trigger => Some(ReuseMode::Prepared),
        ReuseOrigin::Profile => Some(ReuseMode::Filled),
        ReuseOrigin::Other => None,
    }
}

// Rule — A prepared Agent is taken only while nobody has used it. The other two ways also take an Agent with a history.
#[cfg_attr(verus_keep_ghost, verus_spec(unused => ensures reuse_unused_rule(mode, unused)))]
pub fn must_be_unused(mode: ReuseMode) -> bool {
    matches!(mode, ReuseMode::Prepared)
}

// Rule — A prepared Agent that somebody has used is turned away. The other two ways take it with its history.
#[cfg_attr(verus_keep_ghost, verus_spec(turned_away => ensures reuse_used_rule(mode, used, turned_away)))]
pub fn turns_used_away(mode: ReuseMode, used: bool) -> bool {
    must_be_unused(mode) && used
}

/// What happens to the new first message of a reused Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageStep {
    /// The Agent is ready for the message now, so its old schedule ends.
    pub settles: bool,
    /// The message stays on the Agent. Otherwise it lives on only as a command.
    pub keeps: bool,
}

// Rule — A new first message ends the schedule of a Ready Agent only, and it stays on the Agent only when its path binds it there.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures reuse_message_rule(status, attaches, step)))]
pub fn message_step(status: AgentStatus, attaches: bool) -> MessageStep {
    MessageStep {
        settles: matches!(status, AgentStatus::Ready),
        keeps: attaches,
    }
}

// Rule — A reuse for a Trigger or on request advances the Workspace and the Sandbox like a creation. A Workspace profile that finds its place filled changes neither.
#[cfg_attr(verus_keep_ghost, verus_spec(advances => ensures reuse_parents_rule(mode, advances)))]
pub fn advances_parents(mode: ReuseMode) -> bool {
    match mode {
        ReuseMode::Requested | ReuseMode::Prepared => true,
        ReuseMode::Filled => false,
    }
}

// Rule — A binding is written for every reuse that advances the parents, and for every one that has a publication.
#[cfg_attr(verus_keep_ghost, verus_spec(binds => ensures reuse_binding_needed_rule(mode, published, binds)))]
pub fn needs_binding(mode: ReuseMode, published: bool) -> bool {
    published || advances_parents(mode)
}

// Rule — Only the second version of a binding names a publication.
#[cfg_attr(verus_keep_ghost, verus_spec(version => ensures reuse_binding_version_rule(published, version)))]
pub fn binding_version(published: bool) -> i64 {
    if published {
        2
    } else {
        1
    }
}

/// How a reuse is reported.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReuseReport<R> {
    /// A new publication made the reuse.
    Published(R),
    /// The Agent stood already, and nothing was published for it.
    Standing,
}

// Rule — A reuse with a publication is reported with exactly this publication. Without one the Agent stood already.
#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures reuse_report_rule(recorded, report)))]
pub fn reuse_report<R>(recorded: Option<R>) -> ReuseReport<R> {
    match recorded {
        Some(recorded) => ReuseReport::Published(recorded),
        None => ReuseReport::Standing,
    }
}

/// How a candidate shows that it was prepared for its place.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preparation {
    Unasked,
    /// It has a conversation that was opened before its use.
    Warm,
    /// It has such a conversation, or its creation key names the place of a profile.
    WarmOrPlaced,
}

/// Where a candidate comes from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateOrigin {
    Any,
    Profile,
    Trigger,
}

/// What a way of reuse asks of an Agent of this owner, Workspace and profile.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CandidateTerms {
    /// It lives, and nobody has asked to stop it.
    pub running: bool,
    pub origin: CandidateOrigin,
    pub preparation: Preparation,
    /// It has no first message.
    pub silent: bool,
}

// Rule — On request any running Agent is a candidate. A Trigger takes only a running one that a Workspace profile has prepared and nobody has spoken to. The Agent in the place of a profile comes from a Trigger and may have ended.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures reuse_candidate_rule(mode, terms)))]
pub fn candidate_terms(mode: ReuseMode) -> CandidateTerms {
    match mode {
        ReuseMode::Requested => CandidateTerms {
            running: true,
            origin: CandidateOrigin::Any,
            preparation: Preparation::Unasked,
            silent: false,
        },
        ReuseMode::Prepared => CandidateTerms {
            running: true,
            origin: CandidateOrigin::Profile,
            preparation: Preparation::Warm,
            silent: true,
        },
        ReuseMode::Filled => CandidateTerms {
            running: false,
            origin: CandidateOrigin::Trigger,
            preparation: Preparation::WarmOrPlaced,
            silent: false,
        },
    }
}

// Rule — A search for an Agent of any origin names none. A Workspace profile and a Trigger are searched by the name that the record of an Agent stores.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures reuse_origin_name_rule(origin, name)))]
pub fn origin_name(origin: CandidateOrigin) -> Option<&'static str> {
    match origin {
        CandidateOrigin::Any => None,
        CandidateOrigin::Profile => Some("workspace_profile"),
        CandidateOrigin::Trigger => Some("trigger"),
    }
}
