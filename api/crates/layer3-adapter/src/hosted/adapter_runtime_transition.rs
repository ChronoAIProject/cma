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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use crate::codex::{CodexAdapter, CodexSandboxSpec};
    use crate::hosted::HostedBackend;
    use crate::provider::ProviderSandboxRequest;
    use crate::wire::{RequestFrame, ResponseFrame};
    use crate::{
        AdapterError, HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
        HomeVolumeStore, Result, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest,
        RuntimeTransitionAction, RuntimeTransitionPermit, SandboxAdapter, SandboxSpec,
    };

    struct TransitionBackend {
        expected: HomeVolumeAttachment,
        calls: Mutex<Vec<&'static str>>,
    }

    #[async_trait::async_trait]
    impl HostedBackend for TransitionBackend {
        fn verify_retained_home_route(
            &self,
            handle: &RuntimeHandle,
            home: &HomeVolumeRequest,
        ) -> Result<()> {
            assert_eq!(handle.as_str(), "fixture-runtime");
            assert_eq!(home, &self.expected.request);
            Ok(())
        }

        async fn prepare_runtime_transition(
            &self,
            handle: &RuntimeHandle,
            previous: &ProviderSandboxRequest,
            operation_id: &str,
            action: RuntimeTransitionAction,
        ) -> Result<RuntimeTransitionPermit> {
            self.calls.lock().unwrap().push("prepare");
            let identity = crate::hosted::deployment::provider_request_identity(previous)?;
            assert_eq!(identity.generation, 2);
            Ok(RuntimeTransitionPermit {
                runtime: handle.clone(),
                generation: identity.generation,
                controller_uid: "fixture-uid".into(),
                resource_version: "12".into(),
                operation_id: operation_id.into(),
                action,
            })
        }

        async fn suspend_with_permit(
            &self,
            handle: &RuntimeHandle,
            previous: &ProviderSandboxRequest,
            permit: &RuntimeTransitionPermit,
        ) -> Result<()> {
            self.calls.lock().unwrap().push("suspend");
            assert_eq!(handle, &permit.runtime);
            assert_eq!(
                crate::hosted::deployment::provider_request_identity(previous)?.generation,
                permit.generation
            );
            assert_eq!(permit.operation_id, "a".repeat(64));
            assert_eq!(permit.resource_version, "12");
            Ok(())
        }

        async fn resume_with_permit(
            &self,
            handle: &RuntimeHandle,
            previous: &ProviderSandboxRequest,
            next: &ProviderSandboxRequest,
            home: Option<&HomeVolumeAttachment>,
            permit: &RuntimeTransitionPermit,
        ) -> Result<()> {
            self.calls.lock().unwrap().push("resume");
            assert_eq!(handle, &permit.runtime);
            assert_eq!(home, Some(&self.expected));
            assert_eq!(previous.image.uri, next.image.uri);
            assert_eq!(
                crate::hosted::deployment::provider_request_identity(previous)?.generation,
                permit.generation
            );
            assert_eq!(
                crate::hosted::deployment::provider_request_identity(next)?.generation,
                3
            );
            assert_eq!(permit.operation_id, "b".repeat(64));
            assert_eq!(permit.resource_version, "12");
            Ok(())
        }

        async fn fence_runtime_transition(
            &self,
            handle: &RuntimeHandle,
            permit: &RuntimeTransitionPermit,
        ) -> Result<()> {
            self.calls.lock().unwrap().push("fence");
            assert_eq!(handle, &permit.runtime);
            assert_eq!(permit.controller_uid, "fixture-uid");
            assert_eq!(permit.resource_version, "12");
            Ok(())
        }

        async fn provision(&self, _: ProviderSandboxRequest) -> Result<RuntimeHandle> {
            panic!("transition must retain the selected runtime")
        }

        async fn exchange(&self, _: &RuntimeHandle, _: RequestFrame) -> Result<ResponseFrame> {
            panic!("transition must use the provider permit")
        }

        async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
            panic!("transition must retain the selected runtime")
        }
    }

    #[async_trait::async_trait]
    impl HomeVolumeStore for TransitionBackend {
        async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
            Ok(vec![self.expected.clone()])
        }

        async fn prepare(&self, _: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
            panic!("transition must retain the recorded home")
        }

        async fn verify(&self, home: &HomeVolumeAttachment) -> Result<()> {
            assert_eq!(home, &self.expected);
            Ok(())
        }

        async fn remove(&self, _: &HomeVolumeRequest, _: Option<&HomeVolumeReceipt>) -> Result<()> {
            panic!("transition must retain the recorded home")
        }
    }

    #[tokio::test]
    async fn v4_hosted_runtime_transitions_forward_the_original_permit() {
        let request = HomeVolumeRequest {
            scope: None,
            volume_id: "fixture-home".into(),
            sandbox_id: "fixture-sandbox".into(),
            policy: HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-class".into(),
                capacity_gib: 64,
                template_name: "fixture-seed".into(),
                template_generation: "fixture-template".into(),
            },
        };
        let home = HomeVolumeAttachment {
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: request.volume_id.clone(),
                request_sha256: request.computed_sha256(),
                storage_reference: "fixture-volume".into(),
                storage_generation: "fixture-generation".into(),
            },
            request,
        };
        let backend = Arc::new(TransitionBackend {
            expected: home.clone(),
            calls: Mutex::default(),
        });
        let config = CodexSandboxSpec::default();
        let image = config.deployment.image.uri.clone();
        let adapter = CodexAdapter::new(backend.clone(), config).with_home_volumes(backend.clone());
        let adapter: &dyn SandboxAdapter = &adapter;
        let spec = SandboxSpec {
            sandbox_id: "fixture-sandbox".into(),
            home_volume: Some(Box::new(home)),
            ..SandboxSpec::default()
        };
        let retained =
            RuntimeAdoptionRequest::new(2, RuntimeHandle::new("fixture-runtime"), spec.clone())
                .with_expected_image(image);
        let next = RuntimeProvisionRequest::new(3, spec);
        let suspend = adapter
            .prepare_runtime_transition(
                &retained,
                &"a".repeat(64),
                RuntimeTransitionAction::Suspend,
            )
            .await
            .unwrap();
        let mut wrong = suspend.clone();
        wrong.generation += 1;
        assert!(matches!(
            adapter.suspend_runtime_with_permit(&retained, &wrong).await,
            Err(AdapterError::Rejected(_))
        ));
        assert_eq!(*backend.calls.lock().unwrap(), ["prepare"]);
        adapter
            .suspend_runtime_with_permit(&retained, &suspend)
            .await
            .unwrap();
        adapter
            .fence_runtime_transition(&retained, &suspend)
            .await
            .unwrap();
        let resume = adapter
            .prepare_runtime_transition(&retained, &"b".repeat(64), RuntimeTransitionAction::Resume)
            .await
            .unwrap();
        assert_eq!(
            adapter
                .resume_runtime_with_permit(&retained, &next, &resume)
                .await
                .unwrap(),
            retained.handle
        );
        assert_eq!(
            *backend.calls.lock().unwrap(),
            ["prepare", "suspend", "fence", "prepare", "resume"]
        );
    }
}
