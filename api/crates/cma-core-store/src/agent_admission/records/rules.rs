//! Decide whether an earlier admission answers a replayed request.
use crate::agent_admission_replay_source::rules::ReplayRead;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The identity of a stored reuse binding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReuseBinding<'a> {
    pub version: Option<i64>,
    pub has_publication: bool,
    pub owner: Option<&'a str>,
    pub creation_key: Option<&'a str>,
}

/// Why a valid binding names no Agent for this request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingRefusal {
    OtherRequest,
    NoAgent,
}

/// What a replay asks about the first command of a startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupProof {
    Witness,
    Refused,
    Unneeded,
}

/// What the rows of a replayed admission show.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ReplayFact<'a> {
    Absent {
        bound: bool,
    },
    Bound {
        workspace: &'a str,
        requested: &'a str,
        same_profile: bool,
    },
    Keyed {
        same_request: bool,
    },
}

/// The answer to a replayed admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayAnswer {
    NoReplay,
    Existing,
    Damaged,
    Conflict,
}

/// How each stored record of a new admission compares with its receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CreatedAgreement {
    pub workspace: bool,
    pub sandbox: bool,
    pub worktree: bool,
    pub agent: bool,
    /// The first command and its hold, when the Agent is stored.
    pub startup: Option<(bool, bool)>,
    pub provenance: bool,
    pub initial_log: bool,
    pub worktree_event: bool,
    pub agent_event: bool,
    /// The event of the revival, when the admission revived its Sandbox.
    pub revival: Option<bool>,
}

/// What the replay at the time of an unknown commit shows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ReadbackFact<'a> {
    Missing,
    Existing {
        same: bool,
    },
    /// Each pair holds the replayed value and the one that the admission selected.
    Reused {
        recorded: bool,
        agent: (&'a str, &'a str),
        worktree: (&'a str, &'a str),
        same_entry: bool,
    },
}

/// What an admission with an unknown commit reports.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadbackAnswer {
    Confirmed,
    Other,
    Unresolved,
}

// Rule — Only a replay outside a transaction names the snapshot, because a transaction already has one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_replay_snapshot_rule(read, result)))]
pub fn reads_snapshot(read: ReplayRead) -> bool {
    match read {
        ReplayRead::Transaction => false,
        ReplayRead::Snapshot | ReplayRead::UncertainSnapshot => true,
    }
}

// Rule — A binding belongs to a request of the same owner and key, and only the second version names a publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reuse_binding_rule(binding, owner, creation_key, result)))]
pub fn binding_is_request(binding: ReuseBinding<'_>, owner: &str, creation_key: &str) -> bool {
    let shaped = match binding.version {
        Some(1) => !binding.has_publication,
        Some(2) => binding.has_publication,
        _ => false,
    };
    let owned = match binding.owner {
        Some(stored) => stored == owner,
        None => false,
    };
    let keyed = match binding.creation_key {
        Some(stored) => stored == creation_key,
        None => false,
    };
    shaped && owned && keyed
}

// Rule — A binding hands out its Agent only to the request that it recorded, and a changed request is refused before a missing Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reuse_target_rule(fingerprint, requested, agent, result)))]
pub fn bound_agent<'a>(
    fingerprint: Option<&str>,
    requested: &str,
    agent: Option<&'a str>,
) -> Result<&'a str, BindingRefusal> {
    let same = match fingerprint {
        Some(stored) => stored == requested,
        None => false,
    };
    if !same {
        return Err(BindingRefusal::OtherRequest);
    }
    match agent {
        Some(agent) => Ok(agent),
        None => Err(BindingRefusal::NoAgent),
    }
}

// Rule — A recorded startup command is always proved, and without one an Agent that still starts is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_startup_proof_rule(has_command, operation, result)))]
pub fn startup_proof(has_command: bool, operation: Option<&str>) -> StartupProof {
    if has_command {
        return StartupProof::Witness;
    }
    match operation {
        Some(kind) if kind == "start_agent" => StartupProof::Refused,
        _ => StartupProof::Unneeded,
    }
}

// Rule — A replay finds nothing only without a binding, a bound Agent must keep the requested Workspace and profile, and an Agent of the same key must come from the same request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_replay_answer_rule(fact, result)))]
pub fn replay_answer(fact: ReplayFact<'_>) -> ReplayAnswer {
    match fact {
        ReplayFact::Absent { bound } => {
            if bound {
                ReplayAnswer::Damaged
            } else {
                ReplayAnswer::NoReplay
            }
        }
        ReplayFact::Bound {
            workspace,
            requested,
            same_profile,
        } => {
            if workspace == requested && same_profile {
                ReplayAnswer::Existing
            } else {
                ReplayAnswer::Damaged
            }
        }
        ReplayFact::Keyed { same_request } => {
            if same_request {
                ReplayAnswer::Existing
            } else {
                ReplayAnswer::Conflict
            }
        }
    }
}

// Rule — An unknown admission stands only when every record that it wrote is stored exactly, and the event of a revival only when it revived its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures created_receipt_rule(stored, result)))]
pub fn created_receipt_stands(stored: CreatedAgreement) -> bool {
    let startup = match stored.startup {
        Some((command, hold)) => command && hold,
        None => false,
    };
    let revival = match stored.revival {
        Some(event) => event,
        None => true,
    };
    stored.workspace
        && stored.sandbox
        && stored.worktree
        && stored.agent
        && startup
        && stored.provenance
        && stored.initial_log
        && stored.worktree_event
        && stored.agent_event
        && revival
}

// Rule — An unknown commit is confirmed only by exactly the selected Agent, a missing replay or publication leaves it unknown, and any other Agent is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_readback_rule(fact, result)))]
pub fn admission_readback(fact: ReadbackFact<'_>) -> ReadbackAnswer {
    let same = match fact {
        ReadbackFact::Missing => return ReadbackAnswer::Unresolved,
        ReadbackFact::Existing { same } => same,
        ReadbackFact::Reused {
            recorded,
            agent,
            worktree,
            same_entry,
        } => {
            if !recorded {
                return ReadbackAnswer::Unresolved;
            }
            agent.0 == agent.1 && worktree.0 == worktree.1 && same_entry
        }
    };
    if same {
        ReadbackAnswer::Confirmed
    } else {
        ReadbackAnswer::Other
    }
}
