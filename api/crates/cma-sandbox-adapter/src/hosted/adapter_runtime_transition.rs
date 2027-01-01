use crate::hosted::{RetainedPredecessor, RetainedStartupPolicyRequest};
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

    pub(super) async fn verify_transition_home<'a>(
        &self,
        request: &'a RuntimeAdoptionRequest,
    ) -> crate::Result<Option<&'a crate::HomeVolumeAttachment>> {
        let Some(home) = request.spec.home_volume.as_deref() else {
            return Ok(None);
        };
        if home.request.policy.is_native_vct()
            && self
                .backend
                .verifies_native_home_in_transitions(&request.handle)
        {
            home.validate_for(&request.spec.sandbox_id)?;
            self.verify_adoption_home_route(request)?;
            let homes = self.home_volumes.as_ref().ok_or_else(|| {
                AdapterError::Unsupported("durable home storage is not configured".into())
            })?;
            if home
                .request
                .scope
                .as_ref()
                .is_none_or(|scope| !homes.accepts_scope(scope))
            {
                return Err(AdapterError::Rejected(
                    "native home belongs to another authority".into(),
                ));
            }
            return Ok(Some(home));
        }
        self.verify_spec_home(&request.spec).await?;
        self.verify_adoption_home_route(request)?;
        Ok(Some(home))
    }

    pub(super) async fn verify_post_suspend_home(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> crate::Result<()> {
        if request
            .spec
            .home_volume
            .as_deref()
            .is_some_and(|home| home.request.policy.is_native_vct())
            && self
                .backend
                .verifies_native_home_in_transitions(&request.handle)
        {
            return Ok(());
        }
        self.verify_spec_home(&request.spec).await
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
        let home = self.verify_transition_home(request).await?;
        let permit = self
            .backend
            .prepare_runtime_transition_with_home(
                &request.handle,
                &rendered,
                home,
                operation_id,
                action,
            )
            .await?;
        validate_transition_permit(request, &permit, Some(action))?;
        if permit.operation_id != operation_id {
            return Err(AdapterError::Rejected(
                "runtime transition permit changed the admitted operation".into(),
            ));
        }
        Ok(permit)
    }

    pub(in crate::hosted) async fn suspend_with_permit_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> crate::Result<()> {
        validate_transition_permit(request, permit, Some(RuntimeTransitionAction::Suspend))?;
        let rendered = self.retained_request(request, request.generation)?;
        let home = self.verify_transition_home(request).await?;
        self.backend
            .suspend_with_permit_and_home(&request.handle, &rendered, home, permit)
            .await?;
        self.states.lock().await.remove(&request.handle);
        Ok(())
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
        Ok(())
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
        let _ = self.verify_transition_home(request).await?;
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
        self.attach_state(request.handle.clone(), &successor.spec, next_identity)
            .await
    }
}

pub(in crate::hosted::adapter) fn validate_transition_permit(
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

#[cfg(test)]
mod restore_preflight_tests {
    use crate::hosted::memory::lifecycle_tests::{bootstrap_request, envelope, fixture, open};
    use crate::wire::v4::{
        RestoreAndReopenBatchPayload, RetainedDirectoryTombstone, RotateCredentialPayload,
    };
    use crate::{AdapterError, AgentSlot, ConversationId, RuntimeCredential, SandboxAdapter};

    #[tokio::test]
    async fn v4_hosted_restore_rejects_a_malformed_batch_before_effects() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let bootstrap = bootstrap_request(&receiver, "batch-preflight");
        adapter
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap();
        let (writer, _) = open(&adapter, &handle, &receiver, "writer").await;
        let (retired, _) = open(&adapter, &handle, &receiver, "retired").await;
        let retired_open =
            crate::hosted::memory::lifecycle_tests::open_request(&receiver, "retired");
        let stop = envelope(
            &receiver,
            Some("workspace-id"),
            2,
            crate::wire::v4::StopAgentPayload {
                rt_op_id: "a".repeat(64),
                slot: retired.agent_id,
            },
        );
        adapter.stop_agent(&handle, &stop).await.unwrap();
        let before = backend.snapshot(&handle).await.unwrap();
        let mut new_credential = bootstrap.request.credential.clone();
        new_credential.custody_generation = Some(2);
        new_credential.value = RuntimeCredential::new("fixture-replacement-credential");
        let tombstone = RetainedDirectoryTombstone {
            home_identity: receiver.home_identity.clone(),
            incarnation_id: retired_open.request.rt_op_id,
            path: retired.cwd,
        };

        for (index, fault) in ["limit", "home", "worktree", "slot", "conversation"]
            .into_iter()
            .enumerate()
        {
            let mut malformed = writer.clone();
            malformed.agent_id = AgentSlot::new("other");
            malformed.home = writer.home.replace("/writer/", "/other/");
            let mut agents = vec![writer.clone()];
            match fault {
                "limit" => agents.extend((0..16).map(|i| {
                    let mut extra = malformed.clone();
                    let slot = format!("extra-{i}");
                    extra.agent_id = AgentSlot::new(&slot);
                    extra.home = writer.home.replace("/writer/", &format!("/{slot}/"));
                    extra
                })),
                "home" => malformed.home = "/foreign/.cma/agents/other/home".into(),
                "worktree" => malformed.cwd = "/foreign/not-a-worktree".into(),
                "slot" => malformed.agent_id = AgentSlot::new("../foreign"),
                "conversation" => malformed.conversation_id = ConversationId::new(""),
                _ => unreachable!(),
            }
            if fault != "limit" {
                agents.push(malformed);
            }
            let request = envelope(
                &receiver,
                None,
                4 + index as u64,
                RestoreAndReopenBatchPayload {
                    rt_op_id: format!("{:064x}", index + 100),
                    credential: new_credential.clone(),
                    pending_dir_tombstones: vec![tombstone.clone()],
                    agents,
                },
            );
            assert!(
                matches!(
                    adapter.restore_and_reopen_batch(&handle, &request).await,
                    Err(AdapterError::Rejected(_))
                ),
                "{fault}"
            );
            assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
        }
        let prove_original_custody = envelope(
            &receiver,
            None,
            10,
            RotateCredentialPayload {
                rt_op_id: "b".repeat(64),
                credential: bootstrap.request.credential,
            },
        );
        adapter
            .rotate_credential(&handle, &prove_original_custody)
            .await
            .unwrap();
    }
}
