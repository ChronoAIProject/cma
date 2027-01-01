//! Authority checks for a bounded read-only ledger snapshot.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_collection_snapshot_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerRuntimeObservation<'a> {
    pub sandbox: &'a str,
    pub revision: u64,
    pub boot: Option<&'a str>,
    pub generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerRuntimeRequest<'a> {
    pub sandbox: &'a str,
    pub revision: u64,
    pub boot: &'a str,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LedgerGroupObservation<'a> {
    Agent(&'a str),
    Named {
        workspace: &'a str,
        worktree: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LedgerGroupRead<'a> {
    Agent {
        id: &'a str,
        agent_collection: &'static str,
        worktree_collection: &'static str,
        workspace_collection: &'static str,
    },
    Named {
        sandbox: &'a str,
        workspace: &'a str,
        worktree: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures ledger_collection_read_plan_rule(valid, seconds)))]
pub fn ledger_collection_read_plan(valid: bool) -> Option<u64> {
    if valid {
        Some(5)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_collection_release_rule(released, observed, unavailable, result)))]
pub fn ledger_collection_release<T, Error>(
    released: bool,
    observed: Result<T, Error>,
    unavailable: Error,
) -> Result<T, Error> {
    if released {
        observed
    } else {
        Err(unavailable)
    }
}

/// A stale runtime must refuse before the caller tries to decode its Home identity.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures ledger_collection_runtime_rule(observed, expected, agrees)))]
pub fn ledger_collection_runtime(
    observed: LedgerRuntimeObservation<'_>,
    expected: LedgerRuntimeRequest<'_>,
) -> bool {
    if observed.sandbox != expected.sandbox
        || observed.revision != expected.revision
        || observed.generation != Some(expected.generation)
    {
        return false;
    }
    match observed.boot {
        Some(boot) => boot == expected.boot,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures ledger_collection_home_rule(observed, expected, agrees)))]
pub fn ledger_collection_home(observed: Option<&str>, expected: &str) -> bool {
    match observed {
        Some(identity) => identity == expected,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures ledger_group_first_read_rule(group, sandbox, read)))]
pub fn ledger_group_first_read<'a>(
    group: LedgerGroupObservation<'a>,
    sandbox: &'a str,
) -> LedgerGroupRead<'a> {
    match group {
        LedgerGroupObservation::Agent(id) => LedgerGroupRead::Agent {
            id,
            agent_collection: "agents",
            worktree_collection: "worktrees",
            workspace_collection: "workspaces",
        },
        LedgerGroupObservation::Named {
            workspace,
            worktree,
        } => LedgerGroupRead::Named {
            sandbox,
            workspace,
            worktree,
        },
    }
}

/// Both complete parent records must equal their independent physical-name reads.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures ledger_collection_parents_rule(workspace_same, worktree_same, agrees)))]
pub fn ledger_collection_parents(workspace_same: bool, worktree_same: bool) -> bool {
    workspace_same && worktree_same
}

/// Insert the current record only when no earlier record for its key disagrees.
#[cfg_attr(verus_keep_ghost, verus_spec(keep => ensures ledger_collection_dependency_rule(prior_same, current, keep)))]
pub fn ledger_collection_dependency<T>(prior_same: Option<bool>, current: T) -> Option<T> {
    if prior_same == Some(false) {
        None
    } else {
        Some(current)
    }
}
