//! The frozen, generation-reserving plan for an explicitly admitted retained home.

use layer3_adapter::RetainedStartupPolicyPredecessor;
use serde::{Deserialize, Serialize};

use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::runtime_history_rules::{
    retained_transition_custody, retained_transition_header, retained_transition_recheck,
    RetainedTransitionCustody, RetainedTransitionHeader, RetainedTransitionLease,
};
use super::{Agent, Sandbox, SandboxModelError, SandboxRuntimeUpdateRequest, SandboxStatus};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedRuntimeTransitionRequest {
    pub sandbox_id: crate::SandboxId,
    pub owner: crate::SubjectId,
    pub expected_revision: u64,
    pub grant_id: String,
    pub policy_revision: u64,
    pub predecessor: RetainedStartupPolicyPredecessor,
    pub target_image: String,
    pub target_config_digest: String,
    pub journal_recovery: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedRuntimeTransition {
    pub request: RetainedRuntimeTransitionRequest,
    pub successor_generation: u64,
    pub operation_id: String,
}

/// Authenticated startup state credited to the exact bound replacement boot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedRuntimePolicyBinding {
    pub observation: layer3_adapter::RuntimeStartupPolicyObservation,
}

impl RetainedRuntimeTransition {
    // formal: open — Preserve the original manual request and recheck live Revive custody before reading its unconsumed predecessor. | Stored Sandbox transition | runtime_history_rules::{retained_transition_header,retained_transition_recheck,retained_transition_custody} use the exact original request and lease. | sandbox::retained_runtime_transition::tests::retained_transition_refuses_stale_or_foreign_predecessors
    pub(super) fn validate_for(
        &self,
        sandbox: &Sandbox,
        update: &SandboxRuntimeUpdateRequest,
    ) -> Result<(), SandboxModelError> {
        if !retained_transition_header(RetainedTransitionHeader {
            sandbox: self.request.sandbox_id.as_str(),
            original_sandbox: sandbox.id.as_str(),
            owner: self.request.owner.as_str(),
            original_owner: sandbox.owner.as_str(),
            expected_revision: self.request.expected_revision,
            revision: sandbox.revision,
            automatic: update.automatic,
            started: update.started_at.is_some(),
            update_target: &update.target_version,
            request_target: &self.request.target_image,
            successor: self.successor_generation,
            predecessor: self.request.predecessor.generation,
            high_water: sandbox.lifecycle.runtime_generation_high_water,
        }) {
            return Err(invalid());
        }
        if retained_transition_recheck(sandbox.status, update.completed_at.is_some()) {
            let lease = sandbox
                .in_flight_operation()
                .map(|lease| RetainedTransitionLease {
                    operation: &lease.op_id,
                    kind: lease.op_kind,
                    phase: lease.phase,
                });
            match retained_transition_custody(
                lease,
                &self.operation_id,
                sandbox.pending_followup_update(),
                &self.request.target_image,
                self.successor_generation,
                sandbox.lifecycle.runtime_generation_high_water,
                sandbox.lifecycle.suspended_runtime.is_some(),
            ) {
                RetainedTransitionCustody::Refuse => return Err(invalid()),
                RetainedTransitionCustody::Complete => {}
                RetainedTransitionCustody::CheckSuspended => {
                    sandbox.validate_retained_source(&self.request)?;
                }
            }
        }
        Ok(())
    }
}

impl Sandbox {
    pub fn admitted_retained_runtime_transition(&self) -> Option<&RetainedRuntimeTransition> {
        let lease = self.in_flight_operation()?;
        if !matches!(
            lease.op_kind,
            MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
        ) {
            return None;
        }
        let update = self
            .runtime_update_request()
            .filter(|request| request.completed_at.is_none())?;
        update
            .retained_transition
            .as_deref()
            .filter(|transition| match lease.op_kind {
                MajorOpKind::ReviveSandbox => transition.operation_id == lease.op_id,
                MajorOpKind::UpdateSandboxImage => {
                    self.admitted_runtime_update_target()
                        == Some(transition.request.target_image.as_str())
                }
                _ => false,
            })
    }

    /// Release a transition only under the writer that proved no replacement
    /// was dispatched. Keep the settled lease, generation floor and home.
    pub fn abort_unstarted_retained_runtime_transition(
        &mut self,
        lease: &ActiveOpLease,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if self.in_flight_operation() != Some(lease)
            || lease.phase != OpExecPhase::Executing
            || self
                .admitted_retained_runtime_transition()
                .is_none_or(|transition| transition.operation_id != lease.op_id)
            || self.lifecycle.runtime_provision.is_some()
            || self.lifecycle.suspended_runtime.is_none()
            || self.runtime.is_some()
            || crate::seconds_from_rfc3339(&at).is_none()
        {
            return Err(invalid());
        }
        let mut next = self.clone();
        let mut recovery = next.lifecycle.home_recovery.take().ok_or_else(invalid)?;
        let notice = next.lifecycle.paused_notice.clone();
        recovery.resume_pause = None;
        next.lifecycle.cancel_operation();
        next.lifecycle.home_recovery = Some(recovery);
        next.lifecycle.paused_notice = notice;
        next.lifecycle
            .runtime_update
            .as_mut()
            .ok_or_else(invalid)?
            .request = None;
        next.lifecycle.rollback_image = None;
        next.hydrate_pending_followup_update(None)?;
        next.work.settle(at.clone());
        next.transition(SandboxStatus::Paused, at, None)?;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

/// The reserved runtime generation must exceed existing Agent and operation authority.
pub fn next_replacement_runtime_generation(
    authority_generation: u64,
    agents: &[Agent],
) -> Result<u64, SandboxModelError> {
    let highest = agents
        .iter()
        .filter(|agent| agent.status.is_live())
        .filter_map(|agent| agent.conversation.runtime_generation)
        .fold(authority_generation, u64::max);
    highest.checked_add(1).ok_or_else(invalid)
}

pub(super) fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.retained_runtime_transition")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle_test_support::NOW;
    use crate::sandbox::runtime_update_lifecycle_tests::{pause, successor};
    use crate::sandbox::runtime_update_test_support::native;

    fn candidate() -> (Sandbox, RetainedRuntimeTransitionRequest) {
        let mut sandbox = native();
        let image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
        sandbox.runtime.as_mut().unwrap().runtime_version = image.clone();
        pause(&mut sandbox);
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap();
        let request = RetainedRuntimeTransitionRequest {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            expected_revision: sandbox.revision,
            grant_id: "retained-grant".into(),
            policy_revision: 1,
            predecessor: RetainedStartupPolicyPredecessor {
                uid: home
                    .receipt
                    .native_authority
                    .as_ref()
                    .unwrap()
                    .sandbox_uid
                    .clone(),
                resource_version: "17".into(),
                request_sha256: "2".repeat(64),
                home_identity: home.identity().unwrap(),
                image: image.clone(),
                generation: 1,
                journal_recovery: false,
            },
            target_image: image,
            target_config_digest: format!("sha256:{}", "3".repeat(64)),
            journal_recovery: true,
        };
        (sandbox, request)
    }

    #[test]
    fn retained_transition_reserves_same_image_policy_change_once() {
        let (mut sandbox, request) = candidate();
        let original = sandbox.clone();
        let lease = successor(&sandbox, MajorOpKind::ReviveSandbox);
        let admitted = sandbox
            .begin_retained_runtime_transition(request.clone(), &[], NOW.into(), lease.clone())
            .unwrap();
        assert_eq!(admitted.request, request);
        assert_eq!(sandbox.status, SandboxStatus::Reviving);
        assert_eq!(sandbox.in_flight_operation(), Some(&lease));
        assert_eq!(
            sandbox.pending_followup_update(),
            Some(request.target_image.as_str())
        );
        assert!(sandbox.admitted_runtime_update_target().is_none());
        assert_eq!(
            sandbox.lifecycle.runtime_generation_high_water,
            admitted.successor_generation
        );
        assert_eq!(sandbox.lifecycle.home, original.lifecycle.home);
        assert_eq!(
            sandbox.lifecycle.suspended_runtime,
            original.lifecycle.suspended_runtime
        );
        assert_eq!(
            sandbox.admitted_retained_runtime_transition(),
            Some(&admitted)
        );
        assert!(sandbox
            .request_runtime_update(request.target_image, false, NOW.into())
            .is_err());

        let source = sandbox.retained_home_recovery().unwrap();
        assert_eq!(
            source.source_generation,
            admitted.request.predecessor.generation
        );
        assert_eq!(
            source.home_identity,
            admitted.request.predecessor.home_identity
        );
        let changed_generation = admitted.successor_generation + 1;
        let mut invalid = sandbox.clone();
        invalid.lifecycle.runtime_generation_high_water = changed_generation;
        assert!(invalid.validate().is_err());
        assert_eq!(
            sandbox.admitted_retained_runtime_transition(),
            Some(&admitted)
        );
    }

    #[test]
    fn retirement_preempts_both_legs_of_a_retained_runtime_transition() {
        for rotate in [false, true] {
            let (mut sandbox, mut request) = candidate();
            request.target_image = crate::sandbox::runtime_update_lifecycle_tests::image('b');
            let revive = successor(&sandbox, MajorOpKind::ReviveSandbox);
            let transition = sandbox
                .begin_retained_runtime_transition(request, &[], NOW.into(), revive.clone())
                .unwrap();
            if rotate {
                let mut binding = sandbox.retained_runtime_binding().unwrap().clone();
                binding.boot_id = Some("c".repeat(32));
                binding.provision_generation = Some(transition.successor_generation);
                binding.bound_at = NOW.into();
                sandbox
                    .publish_same_image_revival(&revive, binding, NOW.into())
                    .unwrap();
                let update = successor(&sandbox, MajorOpKind::UpdateSandboxImage);
                sandbox
                    .begin_image_rotation(
                        transition.request.target_image.clone(),
                        NOW.into(),
                        update,
                    )
                    .unwrap();
                assert_eq!(sandbox.status, SandboxStatus::Rotating);
            } else {
                assert_eq!(sandbox.status, SandboxStatus::Reviving);
                assert!(sandbox.pending_followup_update().is_some());
            }
            assert_eq!(
                sandbox.admitted_retained_runtime_transition(),
                Some(&transition)
            );

            let old = sandbox.in_flight_operation().unwrap().clone();
            let retire = successor(&sandbox, MajorOpKind::RetireSandbox);
            let before = sandbox.clone();
            let mut skipped_fence = retire.clone();
            skipped_fence.op_fence += 1;
            assert!(sandbox.begin_retirement(NOW.into(), skipped_fence).is_err());
            assert_eq!(sandbox, before);

            sandbox
                .begin_retirement(NOW.into(), retire.clone())
                .unwrap();
            assert_eq!(sandbox.status, SandboxStatus::Retiring);
            assert_eq!(sandbox.in_flight_operation(), Some(&retire));
            assert_eq!(retire.op_fence, old.op_fence + 1);
            assert_eq!(sandbox.revision, before.revision + 1);
            assert_eq!(sandbox.lifecycle.home, before.lifecycle.home);
            assert_eq!(
                sandbox.retained_runtime_binding(),
                before.retained_runtime_binding()
            );
            assert_eq!(
                sandbox.lifecycle.runtime_generation_high_water,
                before.lifecycle.runtime_generation_high_water
            );
            assert_eq!(
                sandbox.runtime_update_request(),
                before.runtime_update_request()
            );
            assert!(sandbox.pending_followup_update().is_none());
            assert!(sandbox.admitted_runtime_update_target().is_none());
            assert!(sandbox.admitted_retained_runtime_transition().is_none());
            assert!(sandbox.lifecycle.rollback_image.is_none());

            let retired = sandbox.clone();
            assert!(sandbox
                .retry_lifecycle(NOW.into(), &old.owner_member, old.op_fence, NOW.into())
                .is_err());
            sandbox.begin_retirement(NOW.into(), retire).unwrap();
            assert_eq!(sandbox, retired);
        }
    }

    #[test]
    fn retained_transition_abort_preserves_its_generation_floor_and_original_home() {
        let (mut sandbox, request) = candidate();
        let original = sandbox.clone();
        let lease = successor(&sandbox, MajorOpKind::ReviveSandbox);
        let admitted = sandbox
            .begin_retained_runtime_transition(request.clone(), &[], NOW.into(), lease.clone())
            .unwrap();
        let mut foreign = lease.clone();
        foreign.op_id = "another-operation".into();
        assert!(sandbox
            .abort_unstarted_retained_runtime_transition(&foreign, NOW.into())
            .is_err());
        sandbox
            .abort_unstarted_retained_runtime_transition(&lease, NOW.into())
            .unwrap();
        assert!(sandbox.pending_followup_update().is_none());
        assert_eq!(sandbox.operation_lease(), Some(&lease));
        assert_eq!(sandbox.status, SandboxStatus::Paused);
        assert_eq!(
            sandbox.lifecycle.suspended_runtime,
            original.lifecycle.suspended_runtime
        );
        assert_eq!(sandbox.lifecycle.home, original.lifecycle.home);
        assert_eq!(
            sandbox.lifecycle.runtime_generation_high_water,
            admitted.successor_generation
        );
        let mut retry = request;
        retry.expected_revision = sandbox.revision;
        let retry_lease = successor(&sandbox, MajorOpKind::ReviveSandbox);
        let admitted_again = sandbox
            .begin_retained_runtime_transition(retry, &[], NOW.into(), retry_lease)
            .unwrap();
        assert!(admitted_again.successor_generation > admitted.successor_generation);
    }

    #[test]
    fn retained_transition_refuses_stale_or_foreign_predecessors() {
        let (sandbox, request) = candidate();
        let lease = successor(&sandbox, MajorOpKind::ReviveSandbox);
        let mut accepted = sandbox.clone();
        let admitted = accepted
            .begin_retained_runtime_transition(request.clone(), &[], NOW.into(), lease.clone())
            .unwrap();
        let record = serde_json::to_vec(&accepted).unwrap();
        let mut loaded: Sandbox = serde_json::from_slice(&record).unwrap();
        loaded.hydrate_operation_lease(Some(lease));
        loaded
            .hydrate_pending_followup_update(Some(admitted.request.target_image.clone()))
            .unwrap();
        loaded.validate().unwrap();
        assert_eq!(
            loaded.admitted_retained_runtime_transition(),
            Some(&admitted)
        );

        for change in [
            "owner",
            "home",
            "revision",
            "generation",
            "member",
            "image",
            "version",
            "target",
            "policy",
            "no_change",
        ] {
            let mut next = sandbox.clone();
            let mut request = request.clone();
            match change {
                "owner" => request.owner = crate::SubjectId("other".into()),
                "home" => request.predecessor.home_identity = "other".into(),
                "revision" => request.expected_revision -= 1,
                "generation" => request.predecessor.generation += 1,
                "member" => request.predecessor.uid = "other".into(),
                "image" => {
                    request.predecessor.image =
                        crate::sandbox::runtime_update_lifecycle_tests::image('d')
                }
                "version" => request.predecessor.resource_version.clear(),
                "target" => request.target_config_digest.clear(),
                "policy" => request.policy_revision = 0,
                "no_change" => request.journal_recovery = false,
                _ => unreachable!(),
            }
            let lease = successor(&sandbox, MajorOpKind::ReviveSandbox);
            assert!(
                next.begin_retained_runtime_transition(request.clone(), &[], NOW.into(), lease)
                    .is_err(),
                "{change}"
            );
            assert_eq!(next, sandbox);
            // Admission consumes the expected revision. A later read can only
            // check the frozen predecessor and its original home.
            if change != "revision" {
                let update = loaded.lifecycle.runtime_update.as_mut().unwrap();
                let entry = update.request.as_mut().unwrap();
                entry.retained_transition.as_mut().unwrap().request = request;
                assert!(loaded.validate().is_err(), "{change}");
            }
        }
    }
}
