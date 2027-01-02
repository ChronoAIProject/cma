//! Immutable initialization request and settlement-input selection.

use crate::workspace::{
    attempt::setup_timeouts,
    rules::{fold_ascii, valid_hex},
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::WorkspaceStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_setup_spec.rs");

/// Source coordinates copied from the admitted Workspace row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InitializeSource<'a> {
    Snapshot {
        url: &'a str,
        reference: Option<&'a str>,
        recorded_commit: Option<&'a str>,
    },
    PublicSnapshot {
        url: &'a str,
        commit: &'a str,
    },
    Git {
        url: &'a str,
        reference: Option<&'a str>,
    },
    Empty,
}

/// The source and exact reference to render into the runtime request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InitializeSourcePlan<'a> {
    Snapshot {
        url: &'a str,
        reference: Option<&'a str>,
    },
    PublicSnapshot {
        url: &'a str,
        commit: &'a str,
    },
    Clone {
        url: &'a str,
        reference: Option<&'a str>,
    },
    Init,
}

/// Repository connection selection in the immutable profile's location.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InitializeProfileLocation<'a> {
    Snapshot { connection: Option<&'a str> },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InitializeExecution {
    pub clone_depth: u32,
    pub command_seconds: u64,
    pub total_seconds: u64,
}

/// The provenance observation is made only after admitting this operation kind and status.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InitializeProvenance<P, E> {
    Unread,
    Read(Result<P, E>),
}

/// All immutable request values selected before encoding and hashing the envelope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitializeWorkspacePlan<'a, P> {
    pub workspace: &'a str,
    pub name: &'a str,
    pub source: InitializeSourcePlan<'a>,
    pub connection: Option<&'a str>,
    pub clone_depth: u32,
    pub command_seconds: u64,
    pub total_seconds: u64,
    pub operation: &'a str,
    pub origin_fence: u64,
    pub write_fence: u64,
    pub action: &'static str,
    pub provenance: P,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InitializeRequestAction<'a, P, E> {
    Conflict,
    ResolveProvenance,
    ProvenanceRefused(E),
    InvalidSourceCommit,
    MissingExecution,
    Build(InitializeWorkspacePlan<'a, P>),
}

// Rule — Admit only Preparing CreateWorkspace before resolving provenance. Provenance failure wins over an invalid stored snapshot commit, which wins over missing execution. Select the exact source, profile connection, independently capped limits, original effect key and current write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures initialize_request_plan_result(status, lease, workspace, name, source, location, execution, provenance, action)))]
pub fn initialize_request_plan<'a, P, E>(
    status: WorkspaceStatus,
    lease: &'a ActiveOpLease,
    workspace: &'a str,
    name: &'a str,
    source: InitializeSource<'a>,
    location: InitializeProfileLocation<'a>,
    execution: Option<InitializeExecution>,
    provenance: InitializeProvenance<P, E>,
) -> InitializeRequestAction<'a, P, E> {
    let lease = lease.observe();
    if !matches!(status, WorkspaceStatus::Preparing)
        || !matches!(lease.kind, MajorOpKind::CreateWorkspace)
    {
        return InitializeRequestAction::Conflict;
    }
    let provenance = match provenance {
        InitializeProvenance::Unread => return InitializeRequestAction::ResolveProvenance,
        InitializeProvenance::Read(Err(error)) => {
            return InitializeRequestAction::ProvenanceRefused(error)
        }
        InitializeProvenance::Read(Ok(provenance)) => provenance,
    };
    let source = match source {
        InitializeSource::Snapshot {
            url,
            reference,
            recorded_commit,
        } => {
            let reference = match recorded_commit {
                Some(commit) => {
                    if !valid_hex(commit, true) {
                        return InitializeRequestAction::InvalidSourceCommit;
                    }
                    Some(commit)
                }
                None => reference,
            };
            InitializeSourcePlan::Snapshot { url, reference }
        }
        InitializeSource::PublicSnapshot { url, commit } => {
            InitializeSourcePlan::PublicSnapshot { url, commit }
        }
        InitializeSource::Git { url, reference } => InitializeSourcePlan::Clone { url, reference },
        InitializeSource::Empty => InitializeSourcePlan::Init,
    };
    let Some(execution) = execution else {
        return InitializeRequestAction::MissingExecution;
    };
    let connection = match location {
        InitializeProfileLocation::Snapshot { connection } => connection,
        InitializeProfileLocation::Other => None,
    };
    let timeouts = setup_timeouts(
        lease.kind,
        execution.command_seconds,
        execution.total_seconds,
    );
    InitializeRequestAction::Build(InitializeWorkspacePlan {
        workspace,
        name,
        source,
        connection,
        clone_depth: execution.clone_depth,
        command_seconds: timeouts.command_seconds,
        total_seconds: timeouts.total_seconds,
        operation: lease.id,
        origin_fence: lease.origin,
        write_fence: lease.fence,
        action: "initialize-workspace",
        provenance,
    })
}

// Rule — The setup request executes all preparation commands in original order, then all credential commands in original order.
#[cfg_attr(verus_keep_ghost, verus_spec(commands => ensures initialize_commands_result(preparation@, credentials@, commands@)))]
pub fn initialize_commands(
    mut preparation: Vec<String>,
    mut credentials: Vec<String>,
) -> Vec<String> {
    preparation.append(&mut credentials);
    preparation
}

// Rule — Accept exactly 40 or 64 ASCII hexadecimal bytes and lower-case their ASCII letters while retaining every digit and position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_resolved_commit_result(commit, result)))]
pub fn workspace_resolved_commit(commit: &str) -> Option<Vec<u8>> {
    if !valid_hex(commit, true) {
        return None;
    }
    let input = commit.as_bytes();
    let mut bytes = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= input@.len(),
        input@ == commit.spec_bytes(),
        workspace_valid_commit(commit),
        bytes@.len() == index,
        forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] == crate::workspace::folded_ascii(input@[i]),
        decreases input@.len() - index,
    ))]
    while index < input.len() {
        bytes.push(fold_ascii(input[index]));
        index += 1;
    }
    Some(bytes)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InitializeStoredSource {
    Snapshot,
    PublicSnapshot,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InitializeSourceWrite<T> {
    Keep,
    Replace(Option<T>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitializedCommitPlan<T> {
    pub resolved: Vec<u8>,
    pub source: InitializeSourceWrite<T>,
}

// Rule — An initialized candidate only changes the resolved commit and, for either snapshot source, its exact received source commit. Invalid resolved commits refuse the candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures initialized_commit_plan_result(source, resolved, source_commit, plan)))]
pub fn initialized_commit_plan<T>(
    source: InitializeStoredSource,
    resolved: &str,
    source_commit: Option<T>,
) -> Option<InitializedCommitPlan<T>> {
    let resolved = workspace_resolved_commit(resolved)?;
    let source = match source {
        InitializeStoredSource::Snapshot | InitializeStoredSource::PublicSnapshot => {
            InitializeSourceWrite::Replace(source_commit)
        }
        InitializeStoredSource::Other => InitializeSourceWrite::Keep,
    };
    Some(InitializedCommitPlan { resolved, source })
}

// Rule — A current owner send keeps its original reply or error; absence returns the exact owner-expiry error supplied by the port.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures initialization_owner_reply_result(observed, expired, reply)))]
pub fn initialization_owner_reply<T, E>(
    observed: Option<Result<T, E>>,
    expired: E,
) -> Result<T, E> {
    match observed {
        Some(reply) => reply,
        None => Err(expired),
    }
}

// Rule — Only a completed initialization RPC returns a dispatch. A timeout keeps its mapped error instead of selecting an elapsed budget.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures initialization_timed_reply_result(observed, reply)))]
pub fn initialization_timed_reply<T, E>(observed: Result<T, E>) -> Result<Option<T>, E> {
    match observed {
        Ok(reply) => Ok(Some(reply)),
        Err(error) => Err(error),
    }
}

// Rule — Return the exact result of the retained Pod read. An outer timer failure wins without manufacturing an absent Pod.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_workspace_pod_read_result(observed, result)))]
pub fn retained_workspace_pod_read<T, E>(
    observed: Result<Result<Option<T>, E>, E>,
) -> Result<Option<T>, E> {
    match observed {
        Ok(reply) => reply,
        Err(error) => Err(error),
    }
}
