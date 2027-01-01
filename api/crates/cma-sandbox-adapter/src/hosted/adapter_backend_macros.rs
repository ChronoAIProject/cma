// Expand the provider permit methods before async_trait rewrites the hosted interfaces.
#[macro_export]
macro_rules! hosted_backend {
    ($($method:ident($request:ident) -> $response:ident as $variant:ident;)* {
        $($methods:tt)*
    }) => {
        /// Provider lifecycle and supervisor transport used by a hosted adapter.
        #[async_trait::async_trait]
        pub trait HostedBackend: Send + Sync {
            $(
                async fn $method(
                    &self,
                    handle: &RuntimeHandle,
                    request: &v4::$request,
                ) -> Result<v4::$response> {
                    match self.exchange_mutation(handle, &HostedMutation::$variant(request.clone())).await? {
                        HostedMutationReceipt::$variant(receipt) => Ok(receipt),
                        _ => Err(crate::AdapterError::unexpected_reply(stringify!($variant))),
                    }
                }
            )*
            // formal: no decision — Return the original unconditional unsupported watermark response.
            async fn read_sandbox_owner_watermark(
                &self,
                _handle: &RuntimeHandle,
                _receiver: &crate::wire::v4::RuntimeIdentity,
            ) -> crate::Result<crate::owner_protocol::SandboxOwnerWatermark> {
                Err(crate::AdapterError::Unsupported("Sandbox ownership watermark is unavailable".into()))
            }

            // formal: no decision — Return the original unconditional absent prepared-revive scope.
            async fn prepare_revive_receiver(
                &self,
                _handle: &RuntimeHandle,
                _receiver: &crate::wire::v4::RuntimeIdentity,
            ) -> crate::Result<Option<Box<dyn crate::PreparedReviveScope>>> {
                Ok(None)
            }

            // formal: no decision — Return the original unconditional unsupported challenge response.
            async fn challenge_sandbox_owner(
                &self,
                _handle: &RuntimeHandle,
                _owner: &crate::owner_protocol::SandboxTransportOwner,
                _startup_receiver: bool,
            ) -> Result<crate::owner_protocol::SandboxOwnerChallenge> {
                Err(crate::AdapterError::Unsupported("Sandbox ownership exchange is unavailable".into()))
            }

            // formal: no decision — Return the original unconditional unsupported confirmation response.
            async fn confirm_sandbox_owner(
                &self,
                _handle: &RuntimeHandle,
                _confirmation: &crate::owner_protocol::SandboxOwnerConfirmation,
            ) -> Result<crate::owner_protocol::SandboxOwnerAcknowledgement> {
                Err(crate::AdapterError::Unsupported("Sandbox ownership exchange is unavailable".into()))
            }

            /// Observe one persisted runtime handle via a named provider GET without
            /// issuing any fleet inventory LIST.
            // formal: no decision — Return the original unconditional unsupported observation response.
            async fn observe_runtime(
                &self,
                _handle: &RuntimeHandle,
            ) -> Result<Option<RuntimeObservation>> {
                Err(crate::AdapterError::Unsupported(
                    "exact runtime observation is unavailable".into(),
                ))
            }

            /// Resolve the original provider for a fenced transition.
            // formal: no decision — Return the original unconditional absence of transition authority.
            fn transition_backend(&self, _handle: &RuntimeHandle) -> Result<&dyn HostedBackend> {
                Err(crate::AdapterError::Rejected(
                    "runtime has no provider transition authority".into(),
                ))
            }
            /// Whether this backend proves the live native-VCT Claim/Sandbox/PVC graph
            /// directly inside its `*_with_home` transition and suspension entrypoints.
            // formal: no decision — Preserve the fixed false default native Home guarantee.
            fn verifies_native_home_in_transitions(&self, _handle: &RuntimeHandle) -> bool {
                false
            }
            // formal: no decision — Forward the exact original handle, request, operation and action through the selected transition backend.
            async fn prepare_runtime_transition(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                operation_id: &str,
                action: crate::RuntimeTransitionAction,
            ) -> Result<crate::RuntimeTransitionPermit> {
                self.transition_backend(handle)?
                    .prepare_runtime_transition(handle, request, operation_id, action)
                    .await
            }
            // formal: no decision — Forward the original transition request to the default transition adapter.
            async fn prepare_runtime_transition_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                _home: Option<&crate::HomeVolumeAttachment>,
                operation_id: &str,
                action: crate::RuntimeTransitionAction,
            ) -> Result<crate::RuntimeTransitionPermit> {
                self.prepare_runtime_transition(handle, request, operation_id, action)
                    .await
            }
            // formal: no decision — Forward the original handle, request and permit to the resolved backend.
            async fn suspend_with_permit(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                permit: &crate::RuntimeTransitionPermit,
            ) -> Result<()> {
                self.transition_backend(handle)?
                    .suspend_with_permit(handle, request, permit)
                    .await
            }
            // formal: no decision — Preserve the default forwarding of the original handle, request and permit.
            async fn suspend_with_permit_and_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                _home: Option<&crate::HomeVolumeAttachment>,
                permit: &crate::RuntimeTransitionPermit,
            ) -> Result<()> {
                self.suspend_with_permit(handle, request, permit).await
            }
            // formal: no decision — Preserve the default forwarding of the original handle and request.
            async fn suspend_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                _home: Option<&crate::HomeVolumeAttachment>,
            ) -> Result<()> {
                self.suspend(handle, request).await
            }
            // formal: no decision — Preserve the default forwarding of the original handle, request and retirement indicator.
            async fn verify_suspended_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                _home: Option<&crate::HomeVolumeAttachment>,
                for_retirement: bool,
            ) -> Result<()> {
                self.verify_suspended(handle, request, for_retirement).await
            }
            // formal: no decision — Require the original optional Home route before resolving and forwarding to its transition backend.
            async fn resume_with_permit(
                &self,
                handle: &RuntimeHandle,
                previous: &ProviderSandboxRequest,
                next: &ProviderSandboxRequest,
                home: Option<&crate::HomeVolumeAttachment>,
                permit: &crate::RuntimeTransitionPermit,
            ) -> Result<()> {
                if let Some(home) = home {
                    self.verify_retained_home_route(handle, &home.request)?;
                }
                self.transition_backend(handle)?
                    .resume_with_permit(handle, previous, next, home, permit)
                    .await
            }
            // formal: no decision — Resolve the original transition provider and pass the exact permit.
            async fn fence_runtime_transition(
                &self,
                handle: &RuntimeHandle,
                permit: &crate::RuntimeTransitionPermit,
            ) -> Result<()> {
                self.transition_backend(handle)?
                    .fence_runtime_transition(handle, permit)
                    .await
            }
            // formal: no decision — Preserve the original empty default effect.
            async fn release_idle_transport(&self, _handle: &RuntimeHandle) {}
            $($methods)*
        }
    };
}

#[macro_export]
macro_rules! native_hosted_backend {
    ($($methods:tt)*) => {
        impl AgentSandboxBackend {
            // formal: blocked — Apply the original optional funded deadline before binding the resumed runtime. | Native deadline and binding effects | Preserve the actual funded timestamp and ordered calls. | startup_breaker_fresh_resume_revive_and_upgrade_deliver_without_delay
            async fn finish_resume(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                readiness: binding::Readiness<'_>,
            ) -> Result<()> {
                if let Some(until) = request.funded_until {
                    self.client
                        .set_runtime_deadline(handle, request, until)
                        .await?;
                }
                self.bind_resumed(handle, request, readiness).await
            }
        }

        #[async_trait::async_trait]
        impl HostedBackend for AgentSandboxBackend {
            // formal: no decision — Preserve the fixed true native Home guarantee.
            fn verifies_native_home_in_transitions(&self, _handle: &RuntimeHandle) -> bool {
                true
            }
            // formal: no decision — Relay the original provider observation or its absence, with the same conversion and errors.
            async fn observe_runtime(
                &self,
                handle: &RuntimeHandle,
            ) -> Result<Option<RuntimeObservation>> {
                let Some(object) = self.client.get(handle).await? else {
                    return Ok(None);
                };
                observation(&object).map(Some)
            }
            // formal: no decision — Forward the original native transition request and operation to the client.
            async fn prepare_runtime_transition(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                operation_id: &str,
                action: RuntimeTransitionAction,
            ) -> Result<RuntimeTransitionPermit> {
                self.client
                    .prepare_transition(handle, request, operation_id, action)
                    .await
            }
            // formal: no decision — Forward the original request, Home and operation to the native client.
            async fn prepare_runtime_transition_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                operation_id: &str,
                action: RuntimeTransitionAction,
            ) -> Result<RuntimeTransitionPermit> {
                self.client
                    .prepare_transition_with_home(handle, request, home, operation_id, action)
                    .await
            }
            // formal: no decision — Keep the original native suspend, assignment removal and transport retirement order.
            async fn suspend_with_permit(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                permit: &RuntimeTransitionPermit,
            ) -> Result<()> {
                self.client
                    .suspend_with_permit(handle, request, permit)
                    .await?;
                self.forget_assignment(handle);
                self.transport.retire(handle).await
            }
            // formal: no decision — Keep the original Home-aware suspend, assignment removal and transport retirement order.
            async fn suspend_with_permit_and_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                permit: &RuntimeTransitionPermit,
            ) -> Result<()> {
                self.client
                    .suspend_with_permit_and_home(handle, request, home, permit)
                    .await?;
                self.forget_assignment(handle);
                self.transport.retire(handle).await
            }
            // formal: no decision — Forget the original assignment before invoking native suspend and retiring transport.
            async fn suspend_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
            ) -> Result<()> {
                self.forget_assignment(handle);
                self.client.suspend_with_home(handle, request, home).await?;
                self.transport.retire(handle).await
            }
            // formal: core — Select the exact retirement or ordinary suspension observation from the caller flag. | hosted::backend_policy::retained_suspension_observation
            async fn verify_suspended_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                for_retirement: bool,
            ) -> Result<()> {
                use $crate::hosted_backend_policy::{retained_suspension_observation, SuspensionObservation};
                match retained_suspension_observation(for_retirement) {
                    SuspensionObservation::Retirement => self.client.verify_retirement_suspension_with_home(handle, request, home).await,
                    SuspensionObservation::Ordinary => self.client.verify_suspended_with_home(handle, request, home).await,
                }
            }
            // formal: no decision — Forward the original permit and Home, then call the original successful-resume continuation.
            async fn resume_with_permit(
                &self,
                handle: &RuntimeHandle,
                previous: &ProviderSandboxRequest,
                next: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                permit: &RuntimeTransitionPermit,
            ) -> Result<()> {
                self.client
                    .resume_with_permit(handle, previous, next, home, permit)
                    .await?;
                self.finish_resume(handle, next, binding::Readiness::Revive).await
            }
            // formal: no decision — Forward the exact handle and permit to the native fencing port.
            async fn fence_runtime_transition(
                &self,
                handle: &RuntimeHandle,
                permit: &RuntimeTransitionPermit,
            ) -> Result<()> {
                self.client.fence_transition(handle, permit).await
            }
            // formal: no decision — Forward the exact idle transport release to the native transport.
            async fn release_idle_transport(&self, handle: &RuntimeHandle) {
                self.transport.release_idle_transport(handle).await;
            }
            $($methods)*
        }
    };
}

#[macro_export]
macro_rules! routing_hosted_backend {
    ($($methods:tt)*) => {
        #[async_trait::async_trait]
        impl HostedBackend for RuntimeBackends {
            // formal: blocked — Resolve the original handle and query its actual transition capability. | Backend trait object | Preserve absence on route failure and forward the backend answer. | retained_runtime_adoption_suspension_and_resume_refuse_cross_cluster_home_without_new_routes
            fn verifies_native_home_in_transitions(&self, handle: &RuntimeHandle) -> bool {
                self.for_handle(handle)
                    .is_ok_and(|backend| backend.verifies_native_home_in_transitions(handle))
            }

            // formal: no decision — Forward the original handle to its resolved provider observation port.
            async fn observe_runtime(
                &self,
                handle: &RuntimeHandle,
            ) -> Result<Option<RuntimeObservation>> {
                self.for_handle(handle)?.observe_runtime(handle).await
            }

            // formal: no decision — Return the original stored-handle backend directly.
            fn transition_backend(&self, handle: &RuntimeHandle) -> Result<&dyn HostedBackend> {
                self.for_handle(handle)
            }

            // formal: no decision — Require the supplied Home route before forwarding the original transition request.
            async fn prepare_runtime_transition_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                operation_id: &str,
                action: cma_sandbox_contract::runtime::RuntimeTransitionAction,
            ) -> Result<cma_sandbox_contract::runtime::RuntimeTransitionPermit<RuntimeHandle>> {
                if let Some(home) = home {
                    self.verify_retained_home_route(handle, &home.request)?;
                }
                self.for_handle(handle)?
                    .prepare_runtime_transition_with_home(handle, request, home, operation_id, action)
                    .await
            }
            // formal: no decision — Require the supplied Home route before forwarding the original suspension and permit.
            async fn suspend_with_permit_and_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                permit: &cma_sandbox_contract::runtime::RuntimeTransitionPermit<RuntimeHandle>,
            ) -> Result<()> {
                if let Some(home) = home {
                    self.verify_retained_home_route(handle, &home.request)?;
                }
                self.for_handle(handle)?
                    .suspend_with_permit_and_home(handle, request, home, permit)
                    .await
            }
            // formal: no decision — Forward the original handle and request to the resolved backend.
            async fn suspend(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
            ) -> Result<()> {
                self.for_handle(handle)?.suspend(handle, request).await
            }
            // formal: no decision — Require the supplied Home route before forwarding the original suspension.
            async fn suspend_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
            ) -> Result<()> {
                if let Some(home) = home {
                    self.verify_retained_home_route(handle, &home.request)?;
                }
                self.for_handle(handle)?
                    .suspend_with_home(handle, request, home)
                    .await
            }
            // formal: no decision — Forward the original handle, request and retirement indicator to the resolved backend.
            async fn verify_suspended(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                for_retirement: bool,
            ) -> Result<()> {
                self.for_handle(handle)?
                    .verify_suspended(handle, request, for_retirement)
                    .await
            }
            // formal: no decision — Require the supplied Home route before forwarding the original suspension observation.
            async fn verify_suspended_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                for_retirement: bool,
            ) -> Result<()> {
                if let Some(home) = home {
                    self.verify_retained_home_route(handle, &home.request)?;
                }
                self.for_handle(handle)?
                    .verify_suspended_with_home(handle, request, home, for_retirement)
                    .await
            }
            // formal: no decision — Forward the original handle and both requests to the resolved backend.
            async fn resume(
                &self,
                handle: &RuntimeHandle,
                previous: &ProviderSandboxRequest,
                next: &ProviderSandboxRequest,
            ) -> Result<()> {
                self.for_handle(handle)?
                    .resume(handle, previous, next)
                    .await
            }
            // formal: no decision — Forward the original handle, both requests and the Home to the resolved backend.
            async fn resume_with_home(
                &self,
                handle: &RuntimeHandle,
                previous: &ProviderSandboxRequest,
                next: &ProviderSandboxRequest,
                home: &HomeVolumeAttachment,
            ) -> Result<()> {
                self.for_handle(handle)?
                    .resume_with_home(handle, previous, next, home)
                    .await
            }
            // formal: no decision — Release idle transport only through the originally resolved handle provider.
            async fn release_idle_transport(&self, handle: &RuntimeHandle) {
                if let Ok(backend) = self.for_handle(handle) {
                    backend.release_idle_transport(handle).await;
                }
            }
            $($methods)*
        }
    };
}
