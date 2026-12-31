// Expand the provider permit methods before async_trait rewrites the hosted interfaces.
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
            async fn read_sandbox_owner_watermark(
                &self,
                _handle: &RuntimeHandle,
                _receiver: &$crate::wire::v4::RuntimeIdentity,
            ) -> $crate::Result<$crate::owner_protocol::SandboxOwnerWatermark> {
                Err($crate::AdapterError::Unsupported("Sandbox ownership watermark is unavailable".into()))
            }

            async fn prepare_revive_receiver(
                &self,
                _handle: &RuntimeHandle,
                _receiver: &crate::wire::v4::RuntimeIdentity,
            ) -> crate::Result<Option<Box<dyn crate::PreparedReviveScope>>> {
                Ok(None)
            }

            async fn challenge_sandbox_owner(
                &self,
                _handle: &RuntimeHandle,
                _owner: &$crate::owner_protocol::SandboxTransportOwner,
                _startup_receiver: bool,
            ) -> Result<$crate::owner_protocol::SandboxOwnerChallenge> {
                Err($crate::AdapterError::Unsupported("Sandbox ownership exchange is unavailable".into()))
            }

            async fn confirm_sandbox_owner(
                &self,
                _handle: &RuntimeHandle,
                _confirmation: &$crate::owner_protocol::SandboxOwnerConfirmation,
            ) -> Result<$crate::owner_protocol::SandboxOwnerAcknowledgement> {
                Err($crate::AdapterError::Unsupported("Sandbox ownership exchange is unavailable".into()))
            }

            /// Observe one persisted runtime handle via a named provider GET without
            /// issuing any fleet inventory LIST.
            async fn observe_runtime(
                &self,
                _handle: &RuntimeHandle,
            ) -> Result<Option<RuntimeObservation>> {
                Err(crate::AdapterError::Unsupported(
                    "exact runtime observation is unavailable".into(),
                ))
            }

            /// Resolve the original provider for a fenced transition.
            fn transition_backend(&self, _handle: &RuntimeHandle) -> Result<&dyn HostedBackend> {
                Err(crate::AdapterError::Rejected(
                    "runtime has no provider transition authority".into(),
                ))
            }
            /// Whether this backend proves the live native-VCT Claim/Sandbox/PVC graph
            /// directly inside its `*_with_home` transition and suspension entrypoints.
            fn verifies_native_home_in_transitions(&self, _handle: &RuntimeHandle) -> bool {
                false
            }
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
            async fn suspend_with_permit_and_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                _home: Option<&crate::HomeVolumeAttachment>,
                permit: &crate::RuntimeTransitionPermit,
            ) -> Result<()> {
                self.suspend_with_permit(handle, request, permit).await
            }
            async fn suspend_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                _home: Option<&crate::HomeVolumeAttachment>,
            ) -> Result<()> {
                self.suspend(handle, request).await
            }
            async fn verify_suspended_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                _home: Option<&crate::HomeVolumeAttachment>,
                for_retirement: bool,
            ) -> Result<()> {
                self.verify_suspended(handle, request, for_retirement).await
            }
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
            async fn fence_runtime_transition(
                &self,
                handle: &RuntimeHandle,
                permit: &crate::RuntimeTransitionPermit,
            ) -> Result<()> {
                self.transition_backend(handle)?
                    .fence_runtime_transition(handle, permit)
                    .await
            }
            async fn release_idle_transport(&self, _handle: &RuntimeHandle) {}
            $($methods)*
        }
    };
}

pub(in crate::hosted) use hosted_backend;

macro_rules! native_hosted_backend {
    ($($methods:tt)*) => {
        impl AgentSandboxBackend {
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
            fn verifies_native_home_in_transitions(&self, _handle: &RuntimeHandle) -> bool {
                true
            }
            async fn observe_runtime(
                &self,
                handle: &RuntimeHandle,
            ) -> Result<Option<RuntimeObservation>> {
                let Some(object) = self.client.get(handle).await? else {
                    return Ok(None);
                };
                observation(&object).map(Some)
            }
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
            async fn verify_suspended_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                for_retirement: bool,
            ) -> Result<()> {
                if for_retirement {
                    return self
                        .client
                        .verify_retirement_suspension_with_home(handle, request, home)
                        .await;
                }
                self.client
                    .verify_suspended_with_home(handle, request, home)
                    .await
            }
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
            async fn fence_runtime_transition(
                &self,
                handle: &RuntimeHandle,
                permit: &RuntimeTransitionPermit,
            ) -> Result<()> {
                self.client.fence_transition(handle, permit).await
            }
            async fn release_idle_transport(&self, handle: &RuntimeHandle) {
                self.transport.release_idle_transport(handle).await;
            }
            $($methods)*
        }
    };
}

pub(in crate::hosted) use native_hosted_backend;

macro_rules! routing_hosted_backend {
    ($($methods:tt)*) => {
        #[async_trait::async_trait]
        impl HostedBackend for RuntimeBackends {
            fn verifies_native_home_in_transitions(&self, handle: &RuntimeHandle) -> bool {
                self.for_handle(handle)
                    .is_ok_and(|backend| backend.verifies_native_home_in_transitions(handle))
            }

            async fn observe_runtime(
                &self,
                handle: &RuntimeHandle,
            ) -> Result<Option<RuntimeObservation>> {
                self.for_handle(handle)?.observe_runtime(handle).await
            }

            fn transition_backend(&self, handle: &RuntimeHandle) -> Result<&dyn HostedBackend> {
                self.for_handle(handle)
            }

            async fn prepare_runtime_transition_with_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                operation_id: &str,
                action: crate::RuntimeTransitionAction,
            ) -> Result<crate::RuntimeTransitionPermit> {
                if let Some(home) = home {
                    self.verify_retained_home_route(handle, &home.request)?;
                }
                self.for_handle(handle)?
                    .prepare_runtime_transition_with_home(handle, request, home, operation_id, action)
                    .await
            }
            async fn suspend_with_permit_and_home(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
                home: Option<&HomeVolumeAttachment>,
                permit: &crate::RuntimeTransitionPermit,
            ) -> Result<()> {
                if let Some(home) = home {
                    self.verify_retained_home_route(handle, &home.request)?;
                }
                self.for_handle(handle)?
                    .suspend_with_permit_and_home(handle, request, home, permit)
                    .await
            }
            async fn suspend(
                &self,
                handle: &RuntimeHandle,
                request: &ProviderSandboxRequest,
            ) -> Result<()> {
                self.for_handle(handle)?.suspend(handle, request).await
            }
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
            async fn release_idle_transport(&self, handle: &RuntimeHandle) {
                if let Ok(backend) = self.for_handle(handle) {
                    backend.release_idle_transport(handle).await;
                }
            }
            $($methods)*
        }
    };
}

pub(in crate::hosted) use routing_hosted_backend;
