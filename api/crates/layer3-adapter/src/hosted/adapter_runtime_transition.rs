use std::collections::BTreeMap;

use super::*;
use crate::wire::v4::{
    AgentReopenOutcome, RestoreAndReopenBatchRequest, RestoreAndReopenBatchResponse,
};
use crate::{RuntimeTransitionAction, RuntimeTransitionPermit};

impl HostedAdapter {
    pub(in crate::hosted) async fn reopen_batch_exact(
        &self,
        handle: &RuntimeHandle,
        request: &RestoreAndReopenBatchRequest,
    ) -> crate::Result<RestoreAndReopenBatchResponse> {
        self.verify_mutation_target(handle, request).await?;
        let mut expected = BTreeMap::new();
        for agent in &request.request.agents {
            if expected
                .insert(&agent.agent_id, &agent.conversation_id)
                .is_some()
            {
                return Err(AdapterError::Rejected(
                    "reopen batch repeats an agent slot".into(),
                ));
            }
        }
        let response = self
            .backend
            .restore_and_reopen_batch(handle, request)
            .await?;
        super::super::exchange::require_mutation_receipt(
            request.authority_fence,
            &request.request.rt_op_id,
            response.authority_fence,
            &response.receipt.rt_op_id,
        )?;
        for outcome in &response.receipt.agents {
            let valid = match outcome {
                AgentReopenOutcome::Reopened(agent) => expected
                    .remove(&agent.agent_id)
                    .is_some_and(|id| id == &agent.conversation_id),
                AgentReopenOutcome::AgentFault(agent) => {
                    expected.remove(&agent.agent_id).is_some() && !agent.code.is_empty()
                }
            };
            if !valid {
                return Err(AdapterError::Rejected(
                    "reopen batch returned an invalid agent outcome".into(),
                ));
            }
        }
        if !expected.is_empty() {
            return Err(AdapterError::Rejected(
                "reopen batch omitted an agent outcome".into(),
            ));
        }
        Ok(response)
    }

    pub(in crate::hosted) async fn resume_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        successor: &crate::RuntimeProvisionRequest,
    ) -> crate::Result<RuntimeHandle> {
        self.transition_exact(request, successor, false, None, None)
            .await
    }

    pub(in crate::hosted) async fn prepare_transition_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        operation_id: &str,
        action: RuntimeTransitionAction,
    ) -> crate::Result<RuntimeTransitionPermit> {
        if !crate::hosted::reply::valid_sha256(operation_id) {
            return Err(AdapterError::Rejected(
                "invalid runtime transition operation ID".into(),
            ));
        }
        let rendered = self.retained_request(request, request.generation)?;
        self.verify_spec_home(&request.spec).await?;
        self.verify_adoption_home_route(request)?;
        let permit = self
            .backend
            .prepare_runtime_transition(&request.handle, &rendered, operation_id, action)
            .await?;
        validate_transition_permit(request, &permit, Some(action))?;
        if permit.operation_id != operation_id {
            return Err(AdapterError::Rejected(
                "runtime transition permit changed the admitted operation".into(),
            ));
        }
        self.verify_spec_home(&request.spec).await?;
        Ok(permit)
    }

    pub(in crate::hosted) async fn suspend_with_permit_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> crate::Result<()> {
        validate_transition_permit(request, permit, Some(RuntimeTransitionAction::Suspend))?;
        let rendered = self.retained_request(request, request.generation)?;
        self.verify_spec_home(&request.spec).await?;
        self.verify_adoption_home_route(request)?;
        self.backend
            .suspend_with_permit(&request.handle, &rendered, permit)
            .await?;
        self.states.lock().await.remove(&request.handle);
        self.verify_spec_home(&request.spec).await
    }

    pub(in crate::hosted) async fn resume_with_permit_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        successor: &crate::RuntimeProvisionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> crate::Result<RuntimeHandle> {
        validate_transition_permit(request, permit, Some(RuntimeTransitionAction::Resume))?;
        self.transition_exact(request, successor, false, None, Some(permit))
            .await
    }

    pub(in crate::hosted) async fn fence_transition_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> crate::Result<()> {
        validate_transition_permit(request, permit, None)?;
        self.retained_request(request, request.generation)?;
        self.verify_spec_home(&request.spec).await?;
        self.verify_adoption_home_route(request)?;
        self.backend
            .fence_runtime_transition(&request.handle, permit)
            .await?;
        self.verify_spec_home(&request.spec).await
    }

    pub(in crate::hosted) async fn upgrade_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        successor: &crate::RuntimeProvisionRequest,
    ) -> crate::Result<RuntimeHandle> {
        self.transition_exact(request, successor, true, None, None)
            .await
    }

    pub(in crate::hosted) async fn upgrade_retained_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        successor: &crate::RuntimeProvisionRequest,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> crate::Result<RuntimeHandle> {
        self.transition_exact(request, successor, true, Some(admission), None)
            .await
    }

    async fn transition_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        successor: &crate::RuntimeProvisionRequest,
        upgrade: bool,
        retained: Option<&crate::RetainedStartupPolicyUpgrade<'_>>,
        permit: Option<&RuntimeTransitionPermit>,
    ) -> crate::Result<RuntimeHandle> {
        let mut allowed = request.spec.clone();
        if let Some(admission) = retained {
            if successor.generation != admission.successor_generation
                || successor.spec.runtime_image.as_deref() != Some(admission.target_image)
            {
                return Err(AdapterError::Rejected(
                    "retained runtime successor differs from its admission".into(),
                ));
            }
            allowed.retained_journal_recovery = Some(admission.journal_recovery);
        } else {
            allowed.reaches.clone_from(&successor.spec.reaches);
        }
        if upgrade {
            if successor.spec.runtime_image.is_none()
                || request.expected_image.is_none()
                || !request.spec.home_volume.as_ref().is_some_and(|home| {
                    home.request.policy.is_native_vct() && home.receipt.native_authority.is_some()
                })
            {
                return Err(AdapterError::Rejected(
                    "runtime upgrade requires an explicit image and original native VCT home"
                        .into(),
                ));
            }
            allowed
                .runtime_image
                .clone_from(&successor.spec.runtime_image);
        }
        if successor.generation <= request.generation || successor.spec != allowed {
            return Err(AdapterError::Rejected(
                "runtime transition must advance generation and retain its admitted specification"
                    .into(),
            ));
        }
        let previous = self.retained_request(request, request.generation)?;
        let previous = if let Some(admission) = retained {
            previous.retained_predecessor_for_digest(None, &admission.predecessor.request_sha256)?
        } else {
            previous
        };
        // Preserve the persisted image even when the deployment default changed.
        let mut resumed = request.clone();
        resumed.spec = successor.spec.clone();
        resumed.generation = successor.generation;
        if upgrade {
            resumed
                .expected_image
                .clone_from(&successor.spec.runtime_image);
        }
        let mut next = self.retained_request(&resumed, successor.generation)?;
        if let Some(admission) = retained {
            let frozen_successor = previous.retained_startup_policy_successor(
                admission.target_image,
                admission.successor_generation,
                admission.journal_recovery,
            )?;
            if next != frozen_successor {
                return Err(AdapterError::Rejected(
                    "rendered retained successor changes its admitted specification".into(),
                ));
            }
        }
        if !upgrade && next.image.uri != previous.image.uri {
            return Err(AdapterError::Rejected(
                "runtime resume must retain the original image".into(),
            ));
        }
        next.funded_until = successor.funded_until;
        self.backend
            .validate_funding(&next, Some(&request.handle))
            .await?;
        let previous_identity = provider_request_identity(&previous)?;
        let next_identity = provider_request_identity(&next)?;
        self.verify_spec_home(&request.spec).await?;
        self.verify_adoption_home_route(request)?;
        {
            let mut states = self.states.lock().await;
            if let Some(state) = states.get(&request.handle) {
                // Suspension on one replica invalidates only that replica's cache.
                // The provider still checks the exact predecessor or successor.
                let cached_before_predecessor = !upgrade
                    && state.provision.sandbox_id == previous_identity.sandbox_id
                    && state.provision.generation < previous_identity.generation
                    && state.provision.image_sha256 == previous_identity.image_sha256
                    && state.provision.runtime_contract == previous_identity.runtime_contract
                    && state.home_volume == request.spec.home_volume
                    && state.home_directory == request.spec.home_directory
                    && state.own_credential == request.spec.own_credential;
                if state.provision != previous_identity
                    && state.provision != next_identity
                    && !cached_before_predecessor
                {
                    return Err(AdapterError::Rejected(
                        "resume conflicts with another runtime generation".into(),
                    ));
                }
            }
            states.remove(&request.handle);
        }
        let home = request.spec.home_volume.as_deref().ok_or_else(|| {
            AdapterError::Rejected("runtime transition requires its persisted home".into())
        })?;
        if let Some(admission) = retained {
            crate::hosted::retained_startup_policy::require(self.backend.as_ref())?
                .upgrade_retained_policy_with_home(
                    &request.handle,
                    &previous,
                    &next,
                    home,
                    admission,
                )
                .await?;
        } else if upgrade {
            self.backend
                .upgrade_with_home(&request.handle, &previous, &next, home)
                .await?;
        } else if let Some(permit) = permit {
            self.backend
                .resume_with_permit(&request.handle, &previous, &next, Some(home), permit)
                .await?;
        } else {
            self.backend
                .resume_with_home(&request.handle, &previous, &next, home)
                .await?;
        }
        self.verify_spec_home(&request.spec).await?;
        self.attach_state(request.handle.clone(), &successor.spec, next_identity)
            .await
    }
}

fn validate_transition_permit(
    request: &RuntimeAdoptionRequest,
    permit: &RuntimeTransitionPermit,
    action: Option<RuntimeTransitionAction>,
) -> crate::Result<()> {
    if permit.runtime != request.handle
        || permit.generation != request.generation
        || action.is_some_and(|expected| permit.action != expected)
        || permit.controller_uid.is_empty()
        || permit.resource_version.is_empty()
        || !crate::hosted::reply::valid_sha256(&permit.operation_id)
    {
        return Err(AdapterError::Rejected(
            "runtime transition permit differs from the admitted identity".into(),
        ));
    }
    Ok(())
}
