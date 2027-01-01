use super::runtime_lifecycle::validate_transition_permit;
use super::HostedAdapter;
use crate::hosted::live::NonexecutingRuntimeProof;
use crate::{
    AdapterError, Result, RuntimeAdoptionRequest, RuntimeTransitionAction, RuntimeTransitionPermit,
};

// formal: blocked — Select the actual retained native Home using its original Wire mode. | Wire Home mode projection | Pass the original attachment and distinct actual mode to the checked native Home rule. | hosted::live::adapter::nonexecuting::tests::nonexecuting_home_selection_preserves_all_three_wire_modes
fn native_home(request: &RuntimeAdoptionRequest) -> Option<&crate::HomeVolumeAttachment> {
    crate::context_policy::native_inspection_home(request.spec.home_volume.as_deref().map(|home| {
        (home, crate::hosted::adapter_attachment::home_mode(home.request.policy.mode))
    }))
}

impl HostedAdapter {
    #[doc(hidden)]
    // formal: blocked — Suspend only the original nonexecuting runtime under its admitted permit and retained native Home. | Async provider transition, Home verification and state lock | Check permit first, match observed controller/version, verify the original Home before and after the effect. | hosted::live::adapter::nonexecuting::tests::nonexecuting_missing_home_never_dispatches
    pub async fn suspend_nonexecuting_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
        proof: &NonexecutingRuntimeProof,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        validate_transition_permit(request, permit, Some(RuntimeTransitionAction::Suspend))?;
        tokio::time::timeout(std::time::Duration::from_secs(150), async {
            let home = native_home(request)
                .ok_or_else(|| {
                    AdapterError::Rejected(
                        "nonexecuting runtime requires its original native home".into(),
                    )
                })?;
            home.validate_for(&request.spec.sandbox_id)?;
            if !crate::hosted_suspension::admitted(
                &proof.handle,
                &proof.sandbox_resource_version,
                home.receipt
                    .native_authority
                    .as_ref()
                    .map(|home| home.sandbox_uid.as_str()),
                permit,
            ) {
                return Err(AdapterError::Rejected(
                    "nonexecuting runtime evidence differs from the admitted Suspend permit".into(),
                ));
            }
            self.verify_adoption_home_route(request)?;
            self.verify_home(home).await?;
            let rendered = self.retained_request(request, request.generation)?;
            self.backend
                .suspend_nonexecuting_runtime(&request.handle, &rendered, home, proof)
                .await?;
            self.states.lock().await.remove(&request.handle);
            self.verify_home(home).await
        })
        .await
        .map_err(|_| {
            AdapterError::Unavailable("nonexecuting runtime suspension timed out".into())
        })?
    }

    #[doc(hidden)]
    // formal: blocked — Inspect only the original native Home under its bounded provider observation. | Async native provider inspection | Return absence for unsupported Home, verify the same Home before and after reading the original runtime. | hosted::live::adapter::nonexecuting::tests::nonexecuting_missing_home_never_dispatches
    pub async fn inspect_nonexecuting_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<NonexecutingRuntimeProof>> {
        bounded(async {
            let Some(home) = native_home(request)
            else {
                return Ok(None);
            };
            home.validate_for(&request.spec.sandbox_id)?;
            self.verify_adoption_home_route(request)?;
            self.verify_home(home).await?;
            let rendered = self.retained_request(request, request.generation)?;
            let proof = self
                .backend
                .inspect_nonexecuting_runtime(&request.handle, &rendered, home)
                .await?;
            self.verify_home(home).await?;
            Ok(proof)
        })
        .await
    }

    #[doc(hidden)]
    // formal: blocked — Verify the original retained nonexecuting evidence against its exact native Home. | Async provider proof and Home checks | Refuse missing/legacy Home, preserve the original proof and both Home checks. | hosted::live::adapter::nonexecuting::tests::nonexecuting_missing_home_never_dispatches
    pub async fn verify_nonexecuting_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
        proof: &NonexecutingRuntimeProof,
    ) -> Result<()> {
        bounded(async {
            let home = native_home(request)
                .ok_or_else(|| {
                    AdapterError::Rejected(
                        "nonexecuting runtime requires its original native home".into(),
                    )
                })?;
            home.validate_for(&request.spec.sandbox_id)?;
            self.verify_adoption_home_route(request)?;
            self.verify_home(home).await?;
            let rendered = self.retained_request(request, request.generation)?;
            self.backend
                .verify_nonexecuting_runtime(&request.handle, &rendered, home, proof)
                .await?;
            self.verify_home(home).await
        })
        .await
    }
}

// formal: blocked — Bound the original native inspection or verification future. | Tokio timeout | Keep the original 30 second deadline and fixed unavailable diagnostic. | hosted::live::adapter::nonexecuting::tests::bounded_nonexecuting_inspection_keeps_original_timeout
async fn bounded<T>(operation: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(std::time::Duration::from_secs(30), operation)
        .await
        .map_err(|_| {
            AdapterError::Unavailable("nonexecuting runtime inspection timed out".into())
        })?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn nonexecuting_observation_deadline_bounds_the_entire_operation() {
        let start = tokio::time::Instant::now();
        let result = bounded(std::future::pending::<Result<()>>()).await;
        assert!(matches!(result, Err(AdapterError::Unavailable(_))));
        assert_eq!(start.elapsed(), std::time::Duration::from_secs(30));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex::{CodexAdapter, CodexSandboxSpec};
    use crate::{HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, RuntimeHandle, SandboxSpec};

    fn request(mode: Option<HomeVolumeMode>) -> RuntimeAdoptionRequest {
        let home_volume = mode.map(|mode| Box::new(HomeVolumeAttachment {
            request: HomeVolumeRequest {
                scope: None, volume_id: "home".into(), sandbox_id: "sandbox".into(),
                policy: HomeVolumePolicy {
                    mode, storage_class: "fixture".into(), capacity_gib: 4,
                    template_name: "template".into(), template_generation: "generation".into(),
                },
            },
            receipt: HomeVolumeReceipt {
                native_authority: None, volume_id: "home".into(), request_sha256: "a".repeat(64),
                storage_reference: "volume".into(), storage_generation: "generation".into(),
            },
        }));
        RuntimeAdoptionRequest::new(1, RuntimeHandle::new("runtime"), SandboxSpec {
            sandbox_id: "sandbox".into(), home_volume, ..Default::default()
        })
    }

    #[test]
    fn nonexecuting_home_selection_preserves_all_three_wire_modes() {
        for (mode, selected) in [
            (None, false), (Some(HomeVolumeMode::LegacySnapshot), false),
            (Some(HomeVolumeMode::NativeVctEmptyV1), true),
            (Some(HomeVolumeMode::NativeVctFullHomeV2), true),
        ] {
            let request = request(mode);
            assert_eq!(native_home(&request).is_some(), selected);
            if selected {
                assert!(std::ptr::eq(native_home(&request).unwrap(), request.spec.home_volume.as_deref().unwrap()));
            }
        }
    }

    #[tokio::test]
    async fn nonexecuting_missing_home_never_dispatches() {
        let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        for mode in [None, Some(HomeVolumeMode::LegacySnapshot)] {
            let request = request(mode);
            let permit = RuntimeTransitionPermit {
                runtime: request.handle.clone(), generation: request.generation,
                controller_uid: "controller".into(), resource_version: "12".into(),
                operation_id: "a".repeat(64), action: RuntimeTransitionAction::Suspend,
            };
            let proof = NonexecutingRuntimeProof {
                version: 1, idle_bootstrap: None, handle: request.handle.clone(),
                request_sha256: "a".repeat(64), home_identity: "h".repeat(43),
                sandbox_generation: 1, sandbox_resource_version: "12".into(),
                pod_name: "pod".into(), pod_uid: "pod-uid".into(), pod_resource_version: "13".into(),
                runtime_container_id: "container".into(), runtime_restart_count: 0,
                state_sha256: "a".repeat(64),
            };
            assert!(adapter.hosted().inspect_nonexecuting_runtime(&request).await.unwrap().is_none());
            for result in [
                adapter.hosted().verify_nonexecuting_runtime(&request, &proof).await,
                adapter.hosted().suspend_nonexecuting_runtime(&request, &proof, &permit).await,
            ] {
                assert!(matches!(result, Err(AdapterError::Rejected(message)) if message == "nonexecuting runtime requires its original native home"));
            }
        }
        assert!(backend.requests().await.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn bounded_nonexecuting_inspection_keeps_original_timeout() {
        let start = tokio::time::Instant::now();
        let result = bounded(std::future::pending::<Result<()>>()).await;
        assert!(matches!(result, Err(AdapterError::Unavailable(message)) if message == "nonexecuting runtime inspection timed out"));
        assert_eq!(start.elapsed(), std::time::Duration::from_secs(30));
        assert_eq!(bounded(async { Ok(7u8) }).await, Ok(7));
        assert_eq!(bounded(async { Err::<(), _>(AdapterError::AccessRevoked) }).await, Err(AdapterError::AccessRevoked));
    }
}
