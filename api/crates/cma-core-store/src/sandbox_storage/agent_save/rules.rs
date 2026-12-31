//! Pure decisions of the save of an Agent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The stored Agent beside the one to save.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentChange {
    pub same_timeout: bool,
    /// The save adds cleanup work that the stored Agent does not have.
    pub adds_debt: bool,
    /// The caller works under the ownership of an Agent.
    pub owner_scoped: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentSaveRoute {
    Conflict,
    /// One update without a transaction.
    Plain,
    /// The owner is fenced in the transaction of the write, and so is the Sandbox when `parent` is set.
    Fenced {
        parent: bool,
    },
}

/// Rule — A save never changes the turn timeout. It is one plain update only without new cleanup work and outside an ownership. Every other save fences the owner first, and exactly the save with new cleanup work also fences the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures agent_save_route_rule(change, route)))]
pub fn agent_save_route(change: AgentChange) -> AgentSaveRoute {
    if !change.same_timeout {
        AgentSaveRoute::Conflict
    } else if change.adds_debt || change.owner_scoped {
        AgentSaveRoute::Fenced {
            parent: change.adds_debt,
        }
    } else {
        AgentSaveRoute::Plain
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupParent {
    Admits,
    /// The Sandbox takes no new cleanup work, because it retires.
    Refuses,
}

/// Rule — A save without new cleanup work asks no Sandbox. A save with such work goes on only when its Sandbox has accepted it.
#[cfg_attr(verus_keep_ghost, verus_spec(parent => ensures cleanup_parent_rule(accepted, parent)))]
pub fn cleanup_parent(accepted: Option<bool>) -> CleanupParent {
    match accepted {
        Some(false) => CleanupParent::Refuses,
        Some(true) | None => CleanupParent::Admits,
    }
}

/// The fields that a save compares beside the identity, the version, the revision and the log position.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentSaveTerms {
    /// Owner, Sandbox, Workspace and Worktree, each in its column and in the record.
    pub lineage: [(&'static str, &'static str); 4],
    /// Markers of a cleanup that holds the Agent.
    pub absent: [&'static str; 2],
    /// Title, Worktree recoveries, profile, settings, resolved Skills and live Skills.
    pub kept: [&'static str; 6],
}

/// Rule — A save replaces only an Agent of the same lineage that no cleanup holds and whose title, recoveries, profile, settings and Skills are still the ones that the caller read.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures agent_save_terms_rule(terms)))]
pub fn agent_save_terms() -> AgentSaveTerms {
    AgentSaveTerms {
        lineage: [
            ("owner", "record.owner"),
            ("sandbox_id", "record.sandbox_id"),
            ("workspace_id", "record.workspace_id"),
            ("worktree_id", "record.worktree_id"),
        ],
        absent: ["channel_reuse_cleanup_execution", "channel_history_seal"],
        kept: [
            "record.title",
            "record.work.worktree_recoveries",
            "record.profile",
            "record.conversation.settings",
            "record.work.resolved_skills",
            "record.work.live_skills",
        ],
    }
}

/// Rule — The record has no field for an empty list. Every other list is stored as it is.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures stored_list_rule(empty, value, stored)))]
pub fn stored_list<T>(empty: bool, value: T) -> Option<T> {
    if empty {
        None
    } else {
        Some(value)
    }
}
