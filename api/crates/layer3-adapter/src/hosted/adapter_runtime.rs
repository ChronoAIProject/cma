use std::collections::BTreeSet;

use super::runtime_identity::{exact_identity_predicate, identity_rejection};
use super::{HostedAdapter, RuntimeState};
use crate::hosted::deployment::{provider_request_identity, ProviderIdentity};
use crate::provider::ProviderSandboxRequest;
use crate::{AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeObservation, SandboxSpec};

#[path = "adopted_home_fields.rs"]
pub(super) mod adopted_home_fields;
#[cfg(test)]
#[path = "adopted_state_tests.rs"]
pub(super) mod adopted_state_tests;

mod status {
    use super::adopted_home_fields;
    use super::{AdapterError, HostedAdapter, RuntimeHandle, RuntimeState};
    use crate::file_read_diagnostics::{measure, Stage};
    use cma_sandbox_adapter::hosted_runtime_status::{
        self, RuntimeStatusRefusal, RuntimeStatusTarget,
    };
    use cma_sandbox_adapter::runtime_status_policy::{
        adopted_runtime_matches, AdoptedRuntimeFields,
    };

    impl HostedAdapter {
        // formal: blocked — Read the original state before ordinary status inspection. | Hosted runtime state and transport | Forward the original handle and the loaded state to the status driver. | runtime_status_requires_exact_persistent_storage_and_does_not_deliver_credentials
        pub(in crate::hosted::adapter) async fn inspect_runtime_status(
            &self,
            handle: &RuntimeHandle,
        ) -> crate::Result<crate::RuntimeStatus> {
            let state = self.known_state(handle).await?;
            self.inspect_status_with_state(handle, &state, false).await
        }

        // formal: blocked — Supply the existing Home read, status exchange and adopted state lock. | Provider Home, status transport and adoption lock | Pass the original exact-mode observation and retain both timing boundaries. | runtime_status_requires_exact_persistent_storage_and_does_not_deliver_credentials
        pub(super) async fn inspect_status_with_state(
            &self,
            handle: &RuntimeHandle,
            state: &RuntimeState,
            exact: bool,
        ) -> crate::Result<crate::RuntimeStatus> {
            hosted_runtime_status::inspect_status_with_state(
                state,
                status_target(state),
                exact,
                &(self, handle),
                |(adapter, _), home| {
                    Box::pin(async move {
                        crate::reopen_diagnostics::measure(
                            "pre_status_home",
                            measure(Stage::HomeBeforeStatus, adapter.verify_home(home)),
                        )
                        .await
                    })
                },
                crate::HomeVolumeAttachment::identity,
                |(adapter, handle), expected| {
                    Box::pin(adapter.require_adopted_state(handle, expected))
                },
                |request| async move {
                    crate::reopen_diagnostics::measure(
                        "status_exchange",
                        self.exchange(handle, request),
                    )
                    .await
                },
                refusal,
            )
            .await
        }

        // formal: blocked — Supply the original prepared Agent status reads and provider exchange. | Hosted runtime state, provider Home and adoption lock | Forward the original request, handle and full retained state to the Adapter driver. | prepared_agent_status_correlation_requires_exact_echo
        pub(in crate::hosted::adapter) async fn inspect_prepared_agent_status(
            &self,
            handle: &RuntimeHandle,
            request: &crate::PreparedAgentStatusRequest,
        ) -> crate::Result<crate::PreparedAgentStatus> {
            hosted_runtime_status::inspect_prepared_agent_status(
                request,
                self.known_state(handle),
                status_target,
                crate::HomeVolumeAttachment::identity,
                &(self, handle),
                |(adapter, _), home| Box::pin(adapter.verify_home(home)),
                |(adapter, handle), expected| {
                    Box::pin(adapter.require_adopted_state(handle, expected))
                },
                |request| async move { self.exchange(handle, request).await },
                refusal,
            )
            .await
        }

        // formal: blocked — Recheck the full retained state for the same handle. | Runtime state mutex and complete typed Home | Pass the actual locked state and its ordered Home fields to adopted_runtime_matches. | adopted_state_matches_full_retained_home
        pub(super) async fn require_adopted_state(
            &self,
            handle: &RuntimeHandle,
            expected: &RuntimeState,
        ) -> crate::Result<()> {
            let states = self.states.lock().await;
            let observed = states.get(handle).map(|state| {
                (
                    runtime_fields(state),
                    adopted_home_fields::fields(state.home_volume.as_deref()),
                )
            });
            let expected_home = adopted_home_fields::fields(expected.home_volume.as_deref());
            if adopted_runtime_matches(
                (runtime_fields(expected), &expected_home),
                observed
                    .as_ref()
                    .map(|(fields, home)| (*fields, home.as_slice())),
            ) {
                Ok(())
            } else {
                Err(AdapterError::Unavailable(
                    "runtime adoption state was superseded".into(),
                ))
            }
        }
    }

    // formal: no decision — Borrow the non-Home coordinates from the retained state.
    pub(in crate::hosted::adapter) fn runtime_fields(state: &RuntimeState) -> AdoptedRuntimeFields<'_> {
        let RuntimeState {
            own_credential,
            home_directory,
            provision,
            home_volume: _,
        } = state;
        let super::ProviderIdentity {
            sandbox_id,
            generation,
            image_sha256,
            spec_fingerprint,
            runtime_contract,
        } = provision;
        AdoptedRuntimeFields {
            own_credential: *own_credential,
            home_directory,
            sandbox: sandbox_id,
            generation: *generation,
            image: image_sha256,
            spec: spec_fingerprint,
            contract: runtime_contract,
        }
    }

    // formal: no decision — Borrow all three original fields the status request uses.
    fn status_target(state: &RuntimeState) -> RuntimeStatusTarget<'_, crate::HomeVolumeAttachment> {
        RuntimeStatusTarget {
            sandbox: &state.provision.sandbox_id,
            generation: state.provision.generation,
            home: state.home_volume.as_deref(),
        }
    }

    // formal: blocked — Project the Adapter status refusal into the original Layer 3 error. | Cross-crate Adapter and AdapterError | Retain the original error variant and diagnostic at each failed status boundary. | status_refusals_keep_original_adapter_errors
    fn refusal(value: RuntimeStatusRefusal) -> AdapterError {
        match value {
            RuntimeStatusRefusal::MissingHome => {
                AdapterError::Unsupported("runtime has no persistent home".into())
            }
            RuntimeStatusRefusal::ChangedTarget => AdapterError::AccessRevoked,
            RuntimeStatusRefusal::UnexpectedRuntimeStatus => {
                AdapterError::unexpected_reply("runtime status")
            }
            RuntimeStatusRefusal::UnexpectedPreparedAgentStatus => {
                AdapterError::unexpected_reply("prepared agent status")
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{refusal, AdapterError, RuntimeStatusRefusal};

        #[test]
        fn status_refusals_keep_original_adapter_errors() {
            let cases = [
                (
                    RuntimeStatusRefusal::MissingHome,
                    AdapterError::Unsupported("runtime has no persistent home".into()),
                ),
                (RuntimeStatusRefusal::ChangedTarget, AdapterError::AccessRevoked),
                (
                    RuntimeStatusRefusal::UnexpectedRuntimeStatus,
                    AdapterError::Rejected(
                        "runtime returned a reply for a different operation while handling runtime status"
                            .into(),
                    ),
                ),
                (
                    RuntimeStatusRefusal::UnexpectedPreparedAgentStatus,
                    AdapterError::Rejected(
                        "runtime returned a reply for a different operation while handling prepared agent status"
                            .into(),
                    ),
                ),
            ];
            for (value, expected) in cases {
                assert_eq!(refusal(value), expected, "{value:?}");
            }
        }
    }
}

pub(super) use status::runtime_fields;

#[path = "adapter_runtime_transition.rs"]
mod transition;
pub(super) use transition::validate_transition_permit;

impl HostedAdapter {
    pub(super) async fn provision_receipted_exact(
        &self,
        request: &crate::RuntimeProvisionRequest,
        operation_id: &str,
    ) -> crate::Result<crate::RuntimeProvisionReceipt> {
        let mut rendered = self.deployment.render_request(request)?;
        rendered.funded_until = request.funded_until;
        self.verify_spec_home(&request.spec).await?;
        if let Some(home) = &request.spec.home_volume {
            self.backend
                .verify_home_route(&rendered, &home.request)
                .await?;
        }
        self.backend.validate_funding(&rendered, None).await?;
        let identity = provider_request_identity(&rendered)?;
        let request_sha256 = crate::provider_request_digest(request)?;
        let receipt = self
            .backend
            .provision_receipted(rendered, operation_id, &request_sha256)
            .await?;
        receipt.validate()?;
        if receipt.operation_id() != operation_id || receipt.request_sha256() != request_sha256 {
            return Err(AdapterError::Rejected(
                "provider returned another original dispatch receipt".into(),
            ));
        }
        self.verify_spec_home(&request.spec).await?;
        self.attach_state(receipt.handle().clone(), &request.spec, identity)
            .await?;
        Ok(receipt)
    }
    pub(super) fn retained_request(
        &self,
        request: &RuntimeAdoptionRequest,
        generation: u64,
    ) -> crate::Result<crate::provider::ProviderSandboxRequest> {
        if invalid_handle(&request.handle) || request.spec.home_volume.is_none() {
            return Err(AdapterError::Rejected(
                "native suspension requires an exact runtime and persistent home".into(),
            ));
        }
        self.deployment.render_adoption(request, generation)
    }

    pub(super) async fn suspend_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        observe_only: bool,
    ) -> crate::Result<()> {
        let rendered = self.retained_request(request, request.generation)?;
        let home = self.verify_transition_home(request).await?;
        if observe_only {
            self.backend
                .verify_suspended_with_home(&request.handle, &rendered, home, false)
                .await
        } else {
            self.backend
                .suspend_with_home(&request.handle, &rendered, home)
                .await?;
            self.states.lock().await.remove(&request.handle);
            self.verify_post_suspend_home(request).await
        }
    }

    pub(super) async fn inspect_retained_exact(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> crate::Result<crate::RetainedStartupPolicyPredecessor> {
        // The native observer reconciles this render against the stopped member's
        // recorded contract and digest before returning predecessor evidence.
        let candidate = self.retained_request(request, request.generation)?;
        let home = request.spec.home_volume.as_deref().ok_or_else(|| {
            crate::AdapterError::Rejected("retained policy inspection requires a home".into())
        })?;
        self.verify_spec_home(&request.spec).await?;
        self.verify_adoption_home_route(request)?;
        crate::hosted::retained_startup_policy::require(self.backend.as_ref())?
            .inspect_retained_startup_policy(&request.handle, &candidate, home)
            .await
    }

    pub(super) async fn park_retained_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> crate::Result<()> {
        let previous = self.retained_request(request, request.generation)?;
        let home = request.spec.home_volume.as_deref().ok_or_else(|| {
            AdapterError::Rejected("retained policy parking requires a home".into())
        })?;
        self.verify_spec_home(&request.spec).await?;
        self.verify_adoption_home_route(request)?;
        crate::hosted::retained_startup_policy::require(self.backend.as_ref())?
            .park_retained_policy_with_home(&request.handle, &previous, home, admission)
            .await?;
        self.states.lock().await.remove(&request.handle);
        self.verify_spec_home(&request.spec).await
    }

    pub(super) async fn provision_exact(
        &self,
        spec: &SandboxSpec,
        generation: u64,
        funded_until: Option<u64>,
    ) -> crate::Result<RuntimeHandle> {
        let mut request = self.deployment.render_runtime(spec, generation)?;
        request.funded_until = funded_until;
        self.provision_rendered(spec, request).await
    }

    pub(super) async fn provision_rendered(
        &self,
        spec: &SandboxSpec,
        request: ProviderSandboxRequest,
    ) -> crate::Result<RuntimeHandle> {
        if crate::create_allocation::ALLOCATION_DISPATCH
            .try_with(|_| ())
            .is_ok()
            && !self.backend.supports_journaled_create(&request).await?
        {
            return Err(crate::AdapterError::Rejected(
                "runtime route does not support journaled Create".into(),
            ));
        }
        self.verify_spec_home(spec).await?;
        if let Some(home) = &spec.home_volume {
            self.backend
                .verify_home_route(&request, &home.request)
                .await?;
        }
        self.backend.validate_funding(&request, None).await?;
        let identity = provider_request_identity(&request)?;
        let handle = match spec.home_volume.as_deref() {
            Some(home) => self.backend.provision_with_home(request, home).await?,
            None => self.backend.provision(request).await?,
        };
        self.verify_spec_home(spec).await?;
        self.attach_state(handle, spec, identity).await
    }

    pub(crate) async fn observe_runtime_exact(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<Option<RuntimeObservation>> {
        validate_adoption_handle(handle)?;
        let Some(observation) = self.backend.observe_runtime(handle).await? else {
            return Ok(None);
        };
        validate_inventory(std::slice::from_ref(&observation))?;
        if observation.handle != *handle {
            return Err(AdapterError::Rejected(
                "provider returned a different runtime handle".into(),
            ));
        }
        Ok(Some(observation))
    }

    pub(super) async fn inventory_exact(&self) -> crate::Result<Vec<RuntimeObservation>> {
        let mut inventory = self.backend.inventory().await?;
        validate_inventory(&inventory)?;
        inventory.sort_by(|left, right| {
            (&left.sandbox_id, left.generation, &left.handle).cmp(&(
                &right.sandbox_id,
                right.generation,
                &right.handle,
            ))
        });
        Ok(inventory)
    }

    pub(super) async fn adopt_exact(
        &self,
        adoption: &RuntimeAdoptionRequest,
    ) -> crate::Result<Option<RuntimeObservation>> {
        validate_adoption_handle(&adoption.handle)?;
        let request = self
            .deployment
            .render_adoption(adoption, adoption.generation)?;
        self.verify_home_before_adoption(adoption).await?;
        let expected = provider_request_identity(&request)?;
        let observed = self.adopt_rendered(adoption, &request, expected).await?;
        if observed.is_some() {
            crate::reopen_diagnostics::measure(
                "adopt_final_home",
                self.verify_spec_home(&adoption.spec),
            )
            .await?;
        }
        Ok(observed)
    }

    pub(super) async fn inspect_native_fallback(
        &self,
        adoption: &RuntimeAdoptionRequest,
        request: &ProviderSandboxRequest,
        expected: ProviderIdentity,
    ) -> crate::Result<Option<crate::RuntimeInspection>> {
        validate_adoption_handle(&adoption.handle)?;
        self.verify_home_before_adoption(adoption).await?;
        let state = RuntimeState::from_adoption(&adoption.spec, expected.clone());
        let Some(observation) = self.adopt_rendered(adoption, request, expected).await? else {
            return Ok(None);
        };
        // Check the full state before combining the final adoption and initial
        // Status home proofs. Status rechecks it on both sides of dispatch.
        self.require_adopted_state(&adoption.handle, &state).await?;
        let status = self
            .inspect_status_with_state(&adoption.handle, &state, true)
            .await?;
        Ok(Some(crate::RuntimeInspection {
            observation,
            status: Some(status),
        }))
    }

    async fn verify_home_before_adoption(
        &self,
        adoption: &RuntimeAdoptionRequest,
    ) -> crate::Result<()> {
        crate::reopen_diagnostics::measure(
            "adopt_initial_home",
            self.verify_spec_home(&adoption.spec),
        )
        .await?;
        self.verify_adoption_home_route(adoption)
    }

    async fn adopt_rendered(
        &self,
        adoption: &RuntimeAdoptionRequest,
        request: &ProviderSandboxRequest,
        expected: ProviderIdentity,
    ) -> crate::Result<Option<RuntimeObservation>> {
        let observed = match adoption.spec.home_volume.as_deref() {
            Some(home) => {
                self.backend
                    .adopt_with_home(&adoption.handle, request, home)
                    .await?
            }
            None => self.backend.adopt(&adoption.handle, request).await?,
        };
        let Some(observation) = observed else {
            return Ok(None);
        };
        if validate_inventory(std::slice::from_ref(&observation)).is_err() {
            return Err(identity_rejection("inventory"));
        }
        if let Some(predicate) = exact_identity_predicate(&observation, &adoption.handle, &expected)
        {
            return Err(identity_rejection(predicate));
        }
        crate::reopen_diagnostics::measure(
            "adopt_state",
            self.attach_adopted_state(adoption.handle.clone(), &adoption.spec, expected),
        )
        .await?;
        Ok(Some(observation))
    }

    pub(super) async fn reclaim_exact(
        &self,
        observation: &RuntimeObservation,
    ) -> crate::Result<()> {
        validate_inventory(std::slice::from_ref(observation))?;
        self.backend.reclaim(observation).await?;
        self.states.lock().await.remove(&observation.handle);
        Ok(())
    }

    pub(super) async fn attach_state(
        &self,
        handle: RuntimeHandle,
        spec: &SandboxSpec,
        provision: ProviderIdentity,
    ) -> crate::Result<RuntimeHandle> {
        if invalid_handle(&handle) {
            return Err(AdapterError::Rejected(
                "provider returned an invalid runtime handle".into(),
            ));
        }
        let candidate = RuntimeState::from_adoption(spec, provision);
        let mut states = self.states.lock().await;
        if let Some(state) = states.get(&handle) {
            if state == &candidate {
                return Ok(handle);
            }
            return Err(AdapterError::Rejected(format!(
                "provider reused live runtime handle {}",
                handle.0
            )));
        }
        states.insert(handle.clone(), candidate);
        Ok(handle)
    }

    /// Replace only an exact older generation after the provider has proved the
    /// newer identity and rebound its transport. A same-generation or foreign
    /// identity remains a hard conflict; the cache is never an authority source.
    pub(super) async fn attach_adopted_state(
        &self,
        handle: RuntimeHandle,
        spec: &SandboxSpec,
        provision: ProviderIdentity,
    ) -> crate::Result<RuntimeHandle> {
        if invalid_handle(&handle) {
            return Err(AdapterError::Rejected(
                "provider returned an invalid runtime handle".into(),
            ));
        }
        let candidate = RuntimeState::from_adoption(spec, provision);
        let mut states = self.states.lock().await;
        match states.get(&handle) {
            None => {
                states.insert(handle.clone(), candidate);
                Ok(handle)
            }
            Some(current) if current == &candidate => Ok(handle),
            Some(current) if supersedes(current, &candidate) => {
                states.insert(handle.clone(), candidate);
                Ok(handle)
            }
            Some(_) => Err(AdapterError::Rejected(format!(
                "provider reused live runtime handle {}",
                handle.0
            ))),
        }
    }

    pub(super) fn verify_adoption_home_route(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> crate::Result<()> {
        if let Some(home) = &request.spec.home_volume {
            self.backend
                .verify_retained_home_route(&request.handle, &home.request)?;
        }
        Ok(())
    }

    async fn verify_spec_home(&self, spec: &SandboxSpec) -> crate::Result<()> {
        if let Some(home) = &spec.home_volume {
            home.validate_for(&spec.sandbox_id)?;
            self.verify_home(home).await?;
        }
        Ok(())
    }

    pub(super) async fn verify_home(
        &self,
        home: &crate::HomeVolumeAttachment,
    ) -> crate::Result<()> {
        self.home_volumes
            .as_ref()
            .ok_or_else(|| {
                AdapterError::Unsupported("durable home storage is not configured".into())
            })?
            .verify(home)
            .await
    }
}

impl RuntimeState {
    pub(super) fn from_adoption(spec: &SandboxSpec, provision: ProviderIdentity) -> Self {
        Self {
            own_credential: spec.own_credential,
            home_directory: spec.home_directory.clone(),
            provision,
            home_volume: spec.home_volume.clone(),
        }
    }
}

fn validate_adoption_handle(handle: &RuntimeHandle) -> crate::Result<()> {
    if invalid_handle(handle) {
        Err(AdapterError::Rejected(
            "runtime adoption handle is invalid".into(),
        ))
    } else {
        Ok(())
    }
}

pub(super) fn supersedes(current: &RuntimeState, candidate: &RuntimeState) -> bool {
    current.provision.sandbox_id == candidate.provision.sandbox_id
        && current.provision.generation < candidate.provision.generation
        && current.own_credential == candidate.own_credential
        && current.home_directory == candidate.home_directory
        && current.home_volume == candidate.home_volume
}

pub(super) fn validate_inventory(inventory: &[RuntimeObservation]) -> crate::Result<()> {
    let mut handles = BTreeSet::new();
    let mut generations = BTreeSet::new();
    for observation in inventory {
        if invalid_handle(&observation.handle)
            || observation.sandbox_id.trim().is_empty()
            || observation.sandbox_id.trim() != observation.sandbox_id
            || observation.sandbox_id.len() > 256
            || observation.sandbox_id.chars().any(char::is_control)
            || observation.generation == 0
            || !sha256_fingerprint(&observation.image_sha256)
            || observation.spec_fingerprint.len() != 43
            || !observation
                .spec_fingerprint
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || observation.runtime_contract.trim().is_empty()
            || observation.runtime_contract.trim() != observation.runtime_contract
            || observation.runtime_contract.len() > 64
            || observation.runtime_contract.chars().any(char::is_control)
            || observation.lifecycle.state.trim().is_empty()
            || observation.lifecycle.state.len() > 128
            || observation.lifecycle.state.chars().any(char::is_control)
            || observation.lifecycle.reason.as_ref().is_some_and(|reason| {
                reason.chars().count() > 1_024
                    || reason.chars().any(|character| {
                        character.is_control() && !matches!(character, '\n' | '\t')
                    })
            })
            || !handles.insert(observation.handle.clone())
            || !generations.insert((observation.sandbox_id.clone(), observation.generation))
        {
            return Err(AdapterError::Rejected(
                "hosted runtime inventory contains an invalid or ambiguous identity".into(),
            ));
        }
    }
    Ok(())
}

fn invalid_handle(handle: &RuntimeHandle) -> bool {
    handle.0.trim().is_empty()
        || handle.0.trim() != handle.0
        || handle.0.len() > 512
        || handle.0.chars().any(char::is_control)
}

fn sha256_fingerprint(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[cfg(test)]
#[path = "adapter_runtime_tests.rs"]
mod tests;

impl HostedAdapter {
    pub(super) async fn deadline_exact(
        &self,
        request: &RuntimeAdoptionRequest,
        until: u64,
    ) -> crate::Result<()> {
        let rendered = self
            .deployment
            .render_adoption(request, request.generation)?;
        self.backend
            .set_runtime_deadline(&request.handle, &rendered, until)
            .await
    }
    pub(super) async fn resources_exact(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<crate::ResourceReading> {
        self.known_state(handle).await?;
        match self
            .exchange(handle, crate::wire::RequestFrame::Resources)
            .await?
        {
            crate::wire::ResponseFrame::Resources(reading) => Ok(reading),
            _ => unreachable!("exchange verifies response operation"),
        }
    }
    pub(super) async fn teardown_exact(&self, handle: &RuntimeHandle) -> crate::Result<()> {
        self.known_state(handle).await?;
        self.backend.teardown(handle).await?;
        self.states.lock().await.remove(handle);
        Ok(())
    }
}
