//! Ordered ordinary initialization continuations and exact discard routing.

use crate::workspace::{attempt::inspection_retry, runtime::RuntimeReply};
use cma_runtime_wire::wire::v4::InitializeWorkspaceFailureEvidence;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_target_continuation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceInitializationInspection<'a, P, R, F> {
    Found {
        parent: P,
        runtime: R,
    },
    Failed {
        failure: F,
        class: &'a str,
        retryable: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceInitializationInspectionAction<P, R, F> {
    Request { parent: P, runtime: R },
    Refused { failure: F, retryable: bool },
}

// Rule — A failed Runtime inspection retains its exact failure and retries unless retirement was conclusive. Only a found parent and Runtime reach initialization request construction.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_initialization_inspection_result(observed, action)))]
pub fn workspace_initialization_inspection<P, R, F>(
    observed: WorkspaceInitializationInspection<'_, P, R, F>,
) -> WorkspaceInitializationInspectionAction<P, R, F> {
    match observed {
        WorkspaceInitializationInspection::Found { parent, runtime } => {
            WorkspaceInitializationInspectionAction::Request { parent, runtime }
        }
        WorkspaceInitializationInspection::Failed {
            failure,
            class,
            retryable,
        } => WorkspaceInitializationInspectionAction::Refused {
            failure,
            retryable: inspection_retry(class, retryable),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceInitializationTargetObservation<P, R, Q, O, E> {
    Request {
        parent: P,
        runtime: R,
        observed: Result<Q, E>,
    },
    Owner {
        parent: P,
        runtime: R,
        request: Q,
        owner: Option<O>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceInitializationTargetAction<P, R, Q, O, E> {
    ConfirmOwner {
        parent: P,
        runtime: R,
        request: Q,
    },
    RequestRefused(E),
    OwnerMissing,
    Pin {
        parent: P,
        runtime: R,
        request: Q,
        owner: O,
    },
}

// Rule — Failed immutable request construction preserves its store error and cannot confirm an owner. A successful request confirms the owner using the exact parent and Runtime. Missing owner defers; confirmed owner carries all four exact observations to the pinned target.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_initialization_target_result(observed, action)))]
pub fn workspace_initialization_target<P, R, Q, O, E>(
    observed: WorkspaceInitializationTargetObservation<P, R, Q, O, E>,
) -> WorkspaceInitializationTargetAction<P, R, Q, O, E> {
    match observed {
        WorkspaceInitializationTargetObservation::Request {
            parent,
            runtime,
            observed,
        } => match observed {
            Err(error) => WorkspaceInitializationTargetAction::RequestRefused(error),
            Ok(request) => WorkspaceInitializationTargetAction::ConfirmOwner {
                parent,
                runtime,
                request,
            },
        },
        WorkspaceInitializationTargetObservation::Owner {
            parent,
            runtime,
            request,
            owner,
        } => match owner {
            None => WorkspaceInitializationTargetAction::OwnerMissing,
            Some(owner) => WorkspaceInitializationTargetAction::Pin {
                parent,
                runtime,
                request,
                owner,
            },
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceInitializationAdapterReply<'a> {
    Stale,
    Discard(&'a InitializeWorkspaceFailureEvidence),
    Unavailable,
}

// Rule — Preserve the exact discard proof, keep stale custody distinct, and carry all remaining adapter failure variants as unavailable for the existing classifier.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures workspace_initialization_reply_result(observed, reply)))]
pub fn workspace_initialization_reply(
    observed: WorkspaceInitializationAdapterReply<'_>,
) -> RuntimeReply<'_> {
    match observed {
        WorkspaceInitializationAdapterReply::Stale => RuntimeReply::Stale,
        WorkspaceInitializationAdapterReply::Discard(proof) => RuntimeReply::Discard(proof),
        WorkspaceInitializationAdapterReply::Unavailable => RuntimeReply::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceInitializationDiscard<D, E> {
    Publish(D),
    Retry(E),
}

// Rule — The publication port may only settle a confirmed actual discard variant. Any other actual adapter error routes to unavailable retry with the original payload.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_initialization_discard_result(error, evidence, action)))]
pub fn workspace_initialization_discard<D, E>(
    error: E,
    evidence: Option<D>,
) -> WorkspaceInitializationDiscard<D, E> {
    match evidence {
        Some(proof) => WorkspaceInitializationDiscard::Publish(proof),
        None => WorkspaceInitializationDiscard::Retry(error),
    }
}

/// Distinct adapter observations before selecting their Workspace retry behavior.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceInitializationFailure<'a> {
    StaleFence,
    InitializeWorkspaceDiscarded(&'a InitializeWorkspaceFailureEvidence),
    PromptNotWritten,
    InputAuthorityUnavailable,
    Unavailable,
    DesktopStarting,
    DesktopFailed,
    NativeClaimNotReady,
    Rejected,
    AdmittedSandboxSpecDrift,
    NativePoolConfigurationDrift,
    NativePoolBindingUidMismatch,
    NativePoolTargetWatermarkDrift,
    NativePoolTargetSuperseded,
    NativePoolDrainUnrecordedClaim,
    NativePoolDrainAttachedMember,
    NativePoolDefinitionAbsent,
    AccessRevoked,
    SkillUpgradeRefused,
    OperationIdentityConflict,
    RuntimeLedgerHold,
    RuntimeStartupHold,
    AtCapacity,
    TransactionCleanupCapacityExhausted,
    RuntimeCapacity,
    Unsupported,
    RuntimeContractMismatch,
    RuntimeTargetStartupExited,
}

// Rule — The actual stale fence and exact discard proof have their own reply; all other distinct adapter failure observations select unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures workspace_initialization_failure_result(observed, reply)))]
pub fn workspace_initialization_failure(
    observed: WorkspaceInitializationFailure<'_>,
) -> RuntimeReply<'_> {
    let reply = match observed {
        WorkspaceInitializationFailure::StaleFence => WorkspaceInitializationAdapterReply::Stale,
        WorkspaceInitializationFailure::InitializeWorkspaceDiscarded(proof) => {
            WorkspaceInitializationAdapterReply::Discard(proof)
        }
        _ => WorkspaceInitializationAdapterReply::Unavailable,
    };
    workspace_initialization_reply(reply)
}
