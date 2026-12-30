//! Plans for the paired in-memory workspace write and publication lookup.

use crate::memory_effect::WorkspaceEffect;
use crate::writer::{
    next_revision, numbered_expiry_first, ordinary_write, paired_write, OrdinaryWrite,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("memory_write_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryWriteRequest<'a> {
    pub previous_revision: u64,
    pub work_fence: u64,
    pub holder: String,
    pub blank_holder: bool,
    pub now: &'a str,
    pub requested_expiry: String,
    pub numbered_expiry: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryWrite<Effect> {
    pub revision: u64,
    pub holder: String,
    pub fence: u64,
    pub next_fence: u64,
    pub expiry: String,
    pub effect: Effect,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MemoryWriteError {
    InvalidLease,
    FenceExhausted,
    RevisionExhausted,
}

/// Rule — Produce the complete ordinary and numbered replacements, or refuse before either write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_write_result(effect, request, result)))]
pub fn plan_memory_write<Target, Agent, Tree, Directory>(
    effect: WorkspaceEffect<Target, Agent, Tree, Directory>,
    request: MemoryWriteRequest<'_>,
) -> Result<MemoryWrite<WorkspaceEffect<Target, Agent, Tree, Directory>>, MemoryWriteError> {
    let paired = paired_write(
        &effect.lease,
        request.work_fence,
        request.requested_expiry,
        request.numbered_expiry,
    );
    let expiry = paired.ordinary_expiry;
    let (fence, next_fence) = match ordinary_write(
        paired.binding.work_fence,
        request.blank_holder,
        request.now,
        &expiry,
    ) {
        OrdinaryWrite::Install { fence, next_fence } => (fence, next_fence),
        OrdinaryWrite::InvalidLease => return Err(MemoryWriteError::InvalidLease),
        OrdinaryWrite::Exhausted => return Err(MemoryWriteError::FenceExhausted),
    };
    let revision =
        next_revision(request.previous_revision).ok_or(MemoryWriteError::RevisionExhausted)?;
    Ok(MemoryWrite {
        revision,
        holder: request.holder,
        fence,
        next_fence,
        expiry,
        effect,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OrdinaryCustody<'a> {
    pub holder: &'a str,
    pub fence: u64,
    pub expiry: &'a str,
}

/// Rule — Only an unchanged ordinary holder and fence can extend the recorded expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_result(previous, actual, result)))]
pub fn ordinary_renews(previous: OrdinaryCustody<'_>, actual: OrdinaryCustody<'_>) -> bool {
    previous.holder == actual.holder
        && previous.fence == actual.fence
        && !numbered_expiry_first(previous.expiry.as_bytes(), actual.expiry.as_bytes())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PublicationLookupError {
    MissingEffect,
    MissingWorkspace,
}

/// Rule — A missing effect takes priority over a missing Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_records_result(effect, workspace, result)))]
pub fn publication_records<T, U>(
    effect: Option<T>,
    workspace: Option<U>,
) -> Result<(T, U), PublicationLookupError> {
    let effect = effect.ok_or(PublicationLookupError::MissingEffect)?;
    let workspace = workspace.ok_or(PublicationLookupError::MissingWorkspace)?;
    Ok((effect, workspace))
}
