//! Exact dispatch custody for changes to the committed Runtime image.

use serde::{Deserialize, Serialize};

use super::{AutomaticRuntimeUpdatePolicy, SandboxRuntimeUpdateRequest};
use crate::SandboxId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeImageEffect {
    pub sandbox_id: SandboxId,
    pub operation_id: String,
    pub attempt: u32,
    pub kind: RuntimeImageEffectKind,
    pub generation: u64,
    pub home_identity: String,
    pub predecessor: String,
    pub target: String,
    pub request_digest: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeImageEffectKind {
    ReplaceSuspendedRuntime,
    ProvisionReplacement,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeImageDispatchReceipt {
    pub effect: RuntimeImageEffect,
    pub dispatch_identity: String,
    pub lease_fence: u64,
    pub admitted_policy_revision: Option<u64>,
    pub state: RuntimeImageDispatchState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeImageDispatchState {
    Reserved,
    ObservedApplied,
    ProvedNoEffect,
    Published,
    HeldForSettlement,
}

impl RuntimeImageDispatchState {
    /// A successful provider effect blocks old-image recovery until publication.
    pub fn blocks_committed_recovery(self) -> bool {
        matches!(
            self,
            Self::Reserved | Self::ObservedApplied | Self::HeldForSettlement
        )
    }

    pub fn blocks_disable_barrier(self) -> bool {
        self == Self::Reserved
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeImageDispatchDecision {
    Reserve,
    Reconcile,
    Hold,
}

/// Evaluate upgrade authority under the current settings and the exact plan
/// the caller read in the Sandbox transaction. Reserving is permitted only
/// while the transaction holds the current work lease and writer fence.
pub fn plan_runtime_image_dispatch(
    effect: &RuntimeImageEffect,
    request: &SandboxRuntimeUpdateRequest,
    receipt: Option<&RuntimeImageDispatchReceipt>,
    policy: Option<&AutomaticRuntimeUpdatePolicy>,
    explicitly_authorized_effect: Option<&RuntimeImageEffect>,
    at: &str,
) -> RuntimeImageDispatchDecision {
    if let Some(receipt) = receipt {
        return if &receipt.effect == effect {
            RuntimeImageDispatchDecision::Reconcile
        } else {
            RuntimeImageDispatchDecision::Hold
        };
    }
    if effect.predecessor == effect.target
        || effect.target != request.target_version
        || request.started_at.is_none()
        || request.completed_at.is_some()
    {
        return RuntimeImageDispatchDecision::Hold;
    }
    let authorized = if request.automatic {
        policy.is_some_and(|policy| policy.covers(request, at))
    } else {
        explicitly_authorized_effect == Some(effect)
    };
    if authorized {
        RuntimeImageDispatchDecision::Reserve
    } else {
        RuntimeImageDispatchDecision::Hold
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::runtime_image_policy::fixture_policy;

    #[test]
    fn disabling_preserves_dispatched_custody_and_refuses_new_effects() {
        let now = "2026-01-02T00:00:00Z";
        let policy = fixture_policy(now);
        let effect = RuntimeImageEffect {
            sandbox_id: SandboxId("sbx_fixture".into()),
            operation_id: "rotation-fixture".into(),
            attempt: 1,
            kind: RuntimeImageEffectKind::ReplaceSuspendedRuntime,
            generation: 2,
            home_identity: "home-fixture".into(),
            predecessor: format!("example.invalid/runtime@sha256:{}", "a".repeat(64)),
            target: format!("example.invalid/runtime@sha256:{}", "b".repeat(64)),
            request_digest: "c".repeat(64),
        };
        let mut request = SandboxRuntimeUpdateRequest {
            target_version: effect.target.clone(),
            requested_at: now.into(),
            automatic: true,
            automatic_enabled_revision: None,
            automatic_policy_revision: None,
            started_at: Some(now.into()),
            completed_at: None,
            failure: None,
            retained_transition: None,
        };
        policy.record_admission(&mut request);
        assert_eq!(
            plan_runtime_image_dispatch(&effect, &request, None, Some(&policy), None, now),
            RuntimeImageDispatchDecision::Reserve,
        );
        assert_eq!(
            plan_runtime_image_dispatch(&effect, &request, None, None, None, now),
            RuntimeImageDispatchDecision::Hold,
        );
        let receipt = RuntimeImageDispatchReceipt {
            effect: effect.clone(),
            dispatch_identity: "dispatch-fixture".into(),
            lease_fence: 1,
            admitted_policy_revision: Some(policy.revision()),
            state: RuntimeImageDispatchState::Reserved,
        };
        assert_eq!(
            plan_runtime_image_dispatch(&effect, &request, Some(&receipt), None, None, now),
            RuntimeImageDispatchDecision::Reconcile,
        );
        let different = RuntimeImageEffect {
            generation: 3,
            ..effect
        };
        assert_eq!(
            plan_runtime_image_dispatch(&different, &request, Some(&receipt), None, None, now),
            RuntimeImageDispatchDecision::Hold,
        );
        assert_eq!(
            effective_runtime_update_policy(Some((2, false)), None),
            EffectiveRuntimeUpdatePolicy::Disabling
        );
        assert_eq!(
            effective_runtime_update_policy(Some((2, false)), Some(1)),
            EffectiveRuntimeUpdatePolicy::Disabling
        );
        assert_eq!(
            effective_runtime_update_policy(Some((2, false)), Some(2)),
            EffectiveRuntimeUpdatePolicy::Disabled
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveRuntimeUpdatePolicy {
    Enabled,
    Disabling,
    Disabled,
    Unavailable,
}

/// A requested disablement is effective only when the writer floor and the
/// scan of admitted effects both cover the current disable revision.
pub fn effective_runtime_update_policy(
    requested: Option<(u64, bool)>,
    completed_barrier_revision: Option<u64>,
) -> EffectiveRuntimeUpdatePolicy {
    match requested {
        None => EffectiveRuntimeUpdatePolicy::Unavailable,
        Some((_, true)) => EffectiveRuntimeUpdatePolicy::Enabled,
        Some((revision, false)) if Some(revision) == completed_barrier_revision => {
            EffectiveRuntimeUpdatePolicy::Disabled
        }
        Some((_, false)) => EffectiveRuntimeUpdatePolicy::Disabling,
    }
}
