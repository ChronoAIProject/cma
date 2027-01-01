//! Preserve the existing refresh request and mode-specific provider protocol.
use cma_runtime_wire::agent::{PermissionLevel, ReasoningEffort};
use std::future::Future;

pub struct RefreshRequest<'a> {
    pub session: &'a str,
    pub operation_sequence: u64,
    pub readiness_receipt: &'a str,
    pub guidance: &'a str,
    pub previous_guidance: &'a [String],
    pub model: &'a str,
    pub effort: ReasoningEffort,
    pub permission: PermissionLevel,
    pub working_directory: Option<&'a str>,
    pub service_origin: Option<&'a str>,
}

pub trait Mode: Sync {
    type Binding: Sync;
    type Transport: Sync;
    type Error: Send;

    fn prepare(
        &self,
        binding: &Self::Binding,
        request: &RefreshRequest<'_>,
    ) -> impl Future<Output = Result<Option<Self::Transport>, Self::Error>> + Send;
    fn goal_absent(
        &self,
        binding: &Self::Binding,
        session: &str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn append(
        &self,
        binding: &Self::Binding,
        request: &RefreshRequest<'_>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn confirm(
        &self,
        binding: &Self::Binding,
        transport: &Self::Transport,
        request: &RefreshRequest<'_>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_context_refresh_mode_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures admitted_goal_absence_rule(observed, allowed)))]
pub fn admitted_goal_allows_refresh(observed: bool) -> bool {
    observed
}
