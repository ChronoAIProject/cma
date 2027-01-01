use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::runtime_binding::{valid_runtime_binding, RuntimeBinding};
use crate::sandbox_operation::operation_owns_work;
use crate::status::SandboxStatus;
use crate::SandboxModelError;
use cma_types::seconds_from_rfc3339;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A suspended runtime retains authority only with its Home and an eligible lifecycle status.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires suspended_home_observation_defined(retained, has_live_runtime, high_water, home, attached),
    ensures suspended_runtime_rule(retained, has_live_runtime, high_water, home, attached, status, result),
))]
pub fn check_suspended_runtime<'a, Home>(
    retained: Option<&RuntimeBinding>,
    has_live_runtime: bool,
    high_water: u64,
    home: Option<(bool, &'a Home)>,
    attached: impl FnOnce(&'a Home) -> bool,
    status: SandboxStatus,
) -> Result<(), SandboxModelError> {
    let Some(binding) = retained else {
        return Ok(());
    };
    let refusal = SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle.execution",
    };
    if has_live_runtime || !valid_runtime_binding(binding, binding.bound_at.as_str()) {
        return Err(refusal);
    }
    match binding.provision_generation {
        Some(generation) if generation > 0 && generation <= high_water => (),
        _ => return Err(refusal),
    }
    match home {
        Some((false, home)) if attached(home) => (),
        _ => return Err(refusal),
    }
    if !matches!(
        status,
        SandboxStatus::Paused
            | SandboxStatus::Reviving
            | SandboxStatus::Rotating
            | SandboxStatus::Failed
            | SandboxStatus::Retiring
    ) {
        return Err(refusal);
    }
    Ok(())
}

/// Resume the same handle under the admitted version, with a newer generation and a different boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires resume_target_observation_defined(previous, proposed, target),
    ensures resumed_binding_rule(previous, proposed, target, result),
))]
pub fn check_resumed_binding<'a>(
    previous: Option<&RuntimeBinding>,
    proposed: &RuntimeBinding,
    target: impl FnOnce() -> Option<&'a str>,
) -> Result<(), SandboxModelError> {
    let Some(previous) = previous else {
        return Ok(());
    };
    let refusal = SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle.execution",
    };
    if proposed.runtime_id.as_str() != previous.runtime_id.as_str() {
        return Err(refusal);
    }
    if proposed.runtime_version.as_str() != target().unwrap_or(previous.runtime_version.as_str()) {
        return Err(refusal);
    }
    let Some(generation) = proposed.provision_generation else {
        return Err(refusal);
    };
    if let Some(previous_generation) = previous.provision_generation {
        if generation <= previous_generation {
            return Err(refusal);
        }
    }
    let Some(boot) = &proposed.boot_id else {
        return Err(refusal);
    };
    if let Some(previous_boot) = &previous.boot_id {
        if boot.as_str() == previous_boot.as_str() {
            return Err(refusal);
        }
    }
    Ok(())
}

/// Publish a stopped runtime only under an executing Pause before both deadlines.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures suspension_publication_rule(status, has_runtime, has_recovery, lease, holder, fence, at, result),
))]
pub fn check_suspension_publication(
    status: SandboxStatus,
    has_runtime: bool,
    has_recovery: bool,
    lease: Option<&ActiveOpLease>,
    holder: &str,
    fence: u64,
    at: &str,
) -> Result<(), SandboxModelError> {
    let refusal = SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle.execution",
    };
    let Some(seconds) = seconds_from_rfc3339(at) else {
        return Err(refusal);
    };
    if seconds > (i64::MAX / 1_000) as u64 {
        return Err(refusal);
    }
    let at_ms = seconds as i64 * 1_000;
    if !matches!(status, SandboxStatus::Pausing) || !has_runtime || !has_recovery {
        return Err(refusal);
    }
    let Some(lease) = lease else {
        return Err(refusal);
    };
    let custody = lease.observe();
    if !operation_owns_work(status, custody.kind)
        || !matches!(custody.kind, MajorOpKind::PauseSandbox)
        || !matches!(custody.phase, OpExecPhase::Executing)
        || custody.owner != holder
        || custody.fence != fence
        || at_ms >= custody.until_ms
        || at_ms >= custody.deadline_ms
    {
        return Err(refusal);
    }
    Ok(())
}
