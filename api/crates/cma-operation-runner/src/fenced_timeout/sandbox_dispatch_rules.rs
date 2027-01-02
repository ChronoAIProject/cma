//! Pure observation and custody decisions for numbered Sandbox dispatch.

use super::{OperationContext, OperationResource, Outcome, PhaseBError};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_dispatch_rules_spec.rs");

/// The provider effect identified by an admitted timed Sandbox operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxEffect {
    PreparedCreate,
    ColdCreate,
    Pause,
    Revive,
    UpdateImage,
}

/// The exact dispatcher route, including the original resource-first refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxDispatch {
    ChildResource,
    ChildOperation,
    Retirement,
    Timed {
        status: SandboxStatus,
        effect: SandboxEffect,
        track_execution: bool,
    },
}

/// Rule — Only a Sandbox claim can dispatch its numbered operation; retirement is separate, and only executing timed operations request tracking.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_dispatch_result(resource, kind, phase, result)))]
pub fn sandbox_dispatch(
    resource: &OperationResource,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> SandboxDispatch {
    if !matches!(resource, OperationResource::Sandbox) {
        return SandboxDispatch::ChildResource;
    }
    let (status, effect) = match kind {
        MajorOpKind::ClaimPreparedSandbox => {
            (SandboxStatus::Provisioning, SandboxEffect::PreparedCreate)
        }
        MajorOpKind::ProvisionSandbox => (SandboxStatus::Provisioning, SandboxEffect::ColdCreate),
        MajorOpKind::PauseSandbox => (SandboxStatus::Pausing, SandboxEffect::Pause),
        MajorOpKind::ReviveSandbox => (SandboxStatus::Reviving, SandboxEffect::Revive),
        MajorOpKind::UpdateSandboxImage => (SandboxStatus::Rotating, SandboxEffect::UpdateImage),
        MajorOpKind::RetireSandbox => return SandboxDispatch::Retirement,
        _ => return SandboxDispatch::ChildOperation,
    };
    SandboxDispatch::Timed {
        status,
        effect,
        track_execution: matches!(phase, OpExecPhase::Executing),
    }
}

/// Rule — Configured lease renewal requires an actual tracker; unconfigured execution retains the observed optional tracker unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_tracker_result(configured, observed, result)))]
pub fn dispatch_tracker<T>(configured: bool, observed: Option<T>) -> Result<Option<T>, Outcome> {
    if configured && observed.is_none() {
        Err(Outcome::Superseded)
    } else {
        Ok(observed)
    }
}

/// The winner of the biased race between custody loss and a scoped forward effect.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ForwardRace<T, Delay, Wake> {
    CustodyLost,
    Effect(Option<Result<T, PhaseBError<Delay, Wake>>>),
}

/// Rule — Only the scoped forward effect's actual output permits checking current custody; either lost custody or a missing effect output refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures forward_race_output_result(observed, result)))]
pub fn forward_race_output<T, Delay, Wake>(
    observed: ForwardRace<T, Delay, Wake>,
) -> Result<Result<T, PhaseBError<Delay, Wake>>, PhaseBError<Delay, Wake>> {
    match observed {
        ForwardRace::Effect(Some(output)) => Ok(output),
        ForwardRace::CustodyLost | ForwardRace::Effect(None) => Err(PhaseBError::CustodyLost),
    }
}

/// Rule — The persisted context must equal the expected context in every field except lease expiry, which can change in either direction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_context_identity_result(persisted, expected, result)))]
pub fn dispatch_context_identity(
    persisted: &OperationContext,
    expected: &OperationContext,
) -> bool {
    persisted.renews_receiver_operation(expected) || expected.renews_receiver_operation(persisted)
}

/// Rule — A fresh rollback read authorizes the next clock check only for the exact persisted context, ignoring its expiry until that check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_rollback_read_result(expected, observed, result)))]
pub fn dispatch_rollback_read(
    expected: &OperationContext,
    observed: Option<OperationContext>,
) -> Option<OperationContext> {
    match observed {
        Some(observed) if dispatch_context_identity(&observed, expected) => Some(observed),
        _ => None,
    }
}

/// Rule — Use the exact refreshed rollback context only strictly before its persisted lease expires; equality refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_live_rollback_result(observed, now_ms, result)))]
pub fn dispatch_live_rollback(observed: OperationContext, now_ms: i64) -> Option<OperationContext> {
    if observed.lease.observe().until_ms > now_ms {
        Some(observed)
    } else {
        None
    }
}

/// Rule — A scoped rollback race keeps the exact arrived result; a lost scope or custody yields an absent proof.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_rollback_race_result(observed, result)))]
pub fn dispatch_rollback_race<T, E>(
    observed: Option<Result<Option<T>, E>>,
) -> Result<Option<T>, E> {
    match observed {
        Some(result) => result,
        None => Ok(None),
    }
}

/// Staged authorization allows the caller to retain its original clock sampling order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorityDecision {
    Refuse,
    Observe,
    Authorize,
}

/// Rule — Grant the exact terminal receipt and refreshed context only when current custody is present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_terminal_result(current, receipt, result)))]
pub fn dispatch_terminal<C, T>(
    current: Option<C>,
    receipt: T,
) -> Result<(C, T), super::Confirmed<()>> {
    match current {
        Some(current) => Ok((current, receipt)),
        None => Err(super::Confirmed::Superseded),
    }
}

/// Rule — Every field of a tracked operation except expiry must match before its clock is read; only strictly live custody can publish.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_current_lease_result(expected, observed, now_ms, result)))]
pub fn dispatch_current_lease(
    expected: &cma_sandbox_domain::lease::ActiveOpLease,
    observed: &cma_sandbox_domain::lease::ActiveOpLease,
    now_ms: Option<i64>,
) -> AuthorityDecision {
    if !(observed.renews(expected) || expected.renews(observed)) {
        return AuthorityDecision::Refuse;
    }
    match now_ms {
        None => AuthorityDecision::Observe,
        Some(now) if observed.observe().until_ms > now => AuthorityDecision::Authorize,
        Some(_) => AuthorityDecision::Refuse,
    }
}

/// A timed effect either runs directly or through the supplied receiver scope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DispatchEffectRoute<S> {
    Scoped(S),
    Direct,
}

/// Rule — Use the actual installed receiver scope when present, otherwise poll the original unscoped effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_effect_route_result(scope, result)))]
pub fn dispatch_effect_route<S>(scope: Option<S>) -> DispatchEffectRoute<S> {
    match scope {
        Some(scope) => DispatchEffectRoute::Scoped(scope),
        None => DispatchEffectRoute::Direct,
    }
}

/// Current tracked custody reads readiness only when configured, then asks the exact tracker for its observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchCurrentScope {
    Original,
    ReadReady,
    ReadTracker,
    Refuse,
}

/// Rule — Unconfigured renewal forwards the original context; configured renewal must report ready before its tracker can be read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_current_scope_result(configured, ready, result)))]
pub fn dispatch_current_scope(configured: bool, ready: Option<bool>) -> DispatchCurrentScope {
    if !configured {
        return DispatchCurrentScope::Original;
    }
    match ready {
        None => DispatchCurrentScope::ReadReady,
        Some(true) => DispatchCurrentScope::ReadTracker,
        Some(false) => DispatchCurrentScope::Refuse,
    }
}

/// One observation in the tracked custody wait, before the next effect or watch operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustodyWaitObservation {
    Registration { present: bool },
    Lease(Option<i64>),
    Clock { until_ms: i64, now_ms: i64 },
    Watch { changed: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustodyWait {
    Pending,
    ReadLease,
    SampleClock(i64),
    Sleep(u64),
    Lost,
}

/// Rule — No tracker stays pending, absence/expiry/closed watch ends custody, and a live tracker sleeps until its exact remaining budget or rereads a changed lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_custody_wait_result(observed, result)))]
pub fn dispatch_custody_wait(observed: CustodyWaitObservation) -> CustodyWait {
    match observed {
        CustodyWaitObservation::Registration { present: true }
        | CustodyWaitObservation::Watch { changed: true } => CustodyWait::ReadLease,
        CustodyWaitObservation::Registration { present: false } => CustodyWait::Pending,
        CustodyWaitObservation::Lease(Some(until_ms)) => CustodyWait::SampleClock(until_ms),
        CustodyWaitObservation::Lease(None) | CustodyWaitObservation::Watch { changed: false } => {
            CustodyWait::Lost
        }
        CustodyWaitObservation::Clock { until_ms, now_ms } => {
            match super::phase_b_budget_ms(now_ms, until_ms) {
                Some(remaining) => CustodyWait::Sleep(remaining),
                None => CustodyWait::Lost,
            }
        }
    }
}

/// A rollback either uses the caller's context or rereads through the exact configured renewal port.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DispatchRollbackSource<S> {
    Original,
    Read(S),
}

/// Rule — Configured renewal requires reading the persisted rollback context; an unconfigured dispatcher keeps its existing local context.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_rollback_source_result(renewal, result)))]
pub fn dispatch_rollback_source<S>(renewal: Option<S>) -> DispatchRollbackSource<S> {
    match renewal {
        Some(port) => DispatchRollbackSource::Read(port),
        None => DispatchRollbackSource::Original,
    }
}
