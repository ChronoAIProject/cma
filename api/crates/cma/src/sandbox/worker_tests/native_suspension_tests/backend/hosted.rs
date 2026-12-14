use super::*;

#[async_trait::async_trait]
impl HostedBackend for NativeBackend {
    async fn supports_journaled_create(
        &self,
        _: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<bool> {
        Ok(self.journaled_create.load(Ordering::SeqCst))
    }
    async fn finalize_create_allocation(
        &self,
        rollback: &layer3_adapter::create_allocation::CreateAllocationRollback,
        _: &dyn layer3_adapter::create_allocation::AllocationRollbackJournal,
    ) -> layer3_adapter::Result<Option<layer3_adapter::create_allocation::CreateAllocationFinality>>
    {
        let released = self.create_finality.load(Ordering::SeqCst);
        Ok(released.then(|| {
            layer3_adapter::create_allocation::CreateAllocationFinality::fixture_absent(
                rollback.clone(),
            )
        }))
    }
    async fn prepare_runtime_transition(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        operation_id: &str,
        action: layer3_adapter::RuntimeTransitionAction,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeTransitionPermit> {
        self.prepare_numbered_transition(handle, request, operation_id, action)
            .await
    }

    async fn fence_runtime_transition(
        &self,
        handle: &RuntimeHandle,
        permit: &layer3_adapter::RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.fence_numbered_transition(handle, permit).await
    }

    async fn suspend_with_permit(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        permit: &layer3_adapter::RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.verify_numbered_transition(
            handle,
            request,
            permit,
            layer3_adapter::RuntimeTransitionAction::Suspend,
        )?;
        self.suspend(handle, request).await
    }

    async fn resume_with_permit(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: Option<&layer3_adapter::HomeVolumeAttachment>,
        permit: &layer3_adapter::RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.verify_numbered_transition(
            handle,
            previous,
            permit,
            layer3_adapter::RuntimeTransitionAction::Resume,
        )?;
        if home
            .and_then(|attachment| attachment.receipt.native_authority.as_ref())
            .is_none_or(|origin| origin.sandbox_uid != permit.controller_uid)
        {
            return Err(absent());
        }
        let pause = self.resume_dispatch_pause.lock().unwrap().take();
        if let Some(pause) = pause {
            pause.entered.notify_one();
            pause.release.notified().await;
        }
        if self.lose_resume_pod_authority.swap(false, Ordering::SeqCst) {
            self.calls.push("resume-pod-authority-lost");
            return Err(layer3_adapter::AdapterError::RuntimePodAuthorityLost);
        }
        self.resume(handle, previous, next).await
    }
    fn retained_startup_policy(
        &self,
    ) -> Option<&dyn layer3_adapter::hosted::HostedRetainedStartupPolicy> {
        Some(self)
    }

    async fn run_recovery_command(
        &self,
        handle: &RuntimeHandle,
        command: &layer3_adapter::hosted::RuntimeRecoveryCommand,
    ) -> layer3_adapter::Result<Vec<u8>> {
        self.run_recovery_fixture(handle, command).await
    }
    async fn suspend_nonexecuting_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &layer3_adapter::HomeVolumeAttachment,
        proof: &layer3_adapter::hosted::NonexecutingRuntimeProof,
    ) -> layer3_adapter::Result<()> {
        if self.change_before_suspend.swap(false, Ordering::SeqCst) {
            self.proof_revision.fetch_add(1, Ordering::SeqCst);
        }
        if self.run_before_suspend.swap(false, Ordering::SeqCst) {
            self.nonexecuting.store(false, Ordering::SeqCst);
        }
        self.verify_nonexecuting_runtime(handle, request, home, proof)
            .await?;
        self.suspend(handle, request).await
    }

    async fn inspect_nonexecuting_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &layer3_adapter::HomeVolumeAttachment,
    ) -> layer3_adapter::Result<Option<layer3_adapter::hosted::NonexecutingRuntimeProof>> {
        use sha2::{Digest, Sha256};
        let pause = self.nonexecuting_inspection_pause.lock().unwrap().take();
        if let Some(pause) = pause {
            pause.entered.notify_one();
            pause.release.notified().await;
        }
        self.inspected_generations
            .lock()
            .unwrap()
            .push(request.metadata["cma/runtime-generation"].parse().unwrap());
        let rows = self.row.lock().await;
        let row = rows.as_ref().ok_or_else(absent)?;
        if !self.nonexecuting.load(Ordering::SeqCst) || row.pod.is_none() {
            return Ok(None);
        }
        if row.observation.handle != *handle || row.request != *request {
            return Err(absent());
        }
        self.calls.push("inspect-nonexecuting");
        Ok(Some(serde_json::from_value(serde_json::json!({
            "version": 1, "handle": handle,
            "request_sha256": format!("{:x}", Sha256::digest(serde_json::to_vec(request).unwrap())),
            "home_identity": home.identity().unwrap(),
            "sandbox_generation": 1,
            "sandbox_resource_version": self.proof_revision.load(Ordering::SeqCst).to_string(),
            "pod_name": "original-pod", "pod_uid": "original-pod-uid",
            "pod_resource_version": self.proof_revision.load(Ordering::SeqCst).to_string(),
            "runtime_container_id": "containerd://original", "runtime_restart_count": 691,
            "state_sha256": "a".repeat(64),
        })).unwrap()))
    }

    async fn reserve_home_request(
        &self,
        _: &ProviderSandboxRequest,
        home: &layer3_adapter::HomeVolumeRequest,
    ) -> layer3_adapter::Result<layer3_adapter::HomeVolumeRequest> {
        let mut home = home.clone();
        if let Some(pools) = &self.pools {
            home.scope = layer3_adapter::HomeVolumeStore::allocation_scope(pools.as_ref());
        }
        Ok(home)
    }
    fn native_pools(&self) -> Option<&dyn layer3_adapter::agent_sandbox::NativePoolControl> {
        self.pools
            .as_deref()
            .map(|pool| pool as &dyn layer3_adapter::agent_sandbox::NativePoolControl)
    }
    async fn select_native_pool(
        &self,
        _: &ProviderSandboxRequest,
        _: &layer3_adapter::RuntimeImage,
        home: &layer3_adapter::HomeVolumeRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::agent_sandbox::NativePoolBinding>> {
        Ok(self
            .pools
            .as_ref()
            .map(|_| super::super::native_pool_tests::Pools::binding(home)))
    }
    async fn upgrade_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &layer3_adapter::HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        assert!(home.request.policy.is_native_vct());
        assert_ne!(previous.image.uri, next.image.uri);
        self.calls.push("upgrade");
        self.resume(handle, previous, next).await
    }

    async fn provision(
        &self,
        mut request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        // Like the native provider, admission and adoption see one keyless
        // request; a journaled allocation's key never reaches the runtime.
        request
            .metadata
            .remove(ProviderSandboxRequest::NATIVE_ALLOCATION_KEY);
        let mut rows = self.row.lock().await;
        if let Some(row) = rows.as_ref() {
            assert_eq!(row.request, request);
            return Ok(row.observation.handle.clone());
        }
        self.calls.push("create");
        let pod = self.inner.provision(request.clone()).await?;
        let mut observation = self
            .inner
            .inventory()
            .await?
            .into_iter()
            .find(|row| row.handle == pod)
            .unwrap();
        observation.handle = RuntimeHandle::new(if self.pools.is_some() {
            // Match the original native Claim/Sandbox authority returned by Pools.
            "agent-sandbox:warm-member:member-uid"
        } else {
            "agent-sandbox:retained-crd:original-uid"
        });
        let handle = observation.handle.clone();
        *rows = Some(Row {
            request,
            pod: Some(pod),
            observation,
        });
        Ok(handle)
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        if self.timeout_inventory.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(30)).await;
            return Err(layer3_adapter::AdapterError::Unavailable(
                "fixture provider deadline".into(),
            ));
        }
        if self.deny_inventory.load(Ordering::SeqCst) {
            return Err(layer3_adapter::AdapterError::Rejected(
                "fixture provider denied".into(),
            ));
        }
        Ok(self
            .row
            .lock()
            .await
            .iter()
            .map(|row| row.observation.clone())
            .collect())
    }
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.adoptions.fetch_add(1, Ordering::SeqCst);
        let pause = self.adoption_pause.lock().unwrap().take();
        if let Some(pause) = pause {
            pause.entered.notify_one();
            pause.release.notified().await;
        }
        let rows = self.row.lock().await;
        let Some(row) = rows.as_ref() else {
            return Ok(None);
        };
        assert_eq!(row.observation.handle, *handle);
        assert_eq!(row.request, *request);
        Ok(Some(row.observation.clone()))
    }
    async fn reclaim(&self, _: &RuntimeObservation) -> layer3_adapter::Result<()> {
        panic!("reconciliation must retain the suspended CRD");
    }
    async fn suspend(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<()> {
        let mut rows = self.row.lock().await;
        let row = rows.as_mut().ok_or_else(absent)?;
        assert_eq!(row.observation.handle, *handle);
        assert_eq!(row.request, *request);
        if let Some(pod) = row.pod.take() {
            self.calls.push("suspend");
            self.inner.teardown(&pod).await?;
            row.observation.lifecycle.state = "suspended".into();
        }
        if self.lose_suspend.swap(false, Ordering::SeqCst) {
            return Err(absent());
        }
        Ok(())
    }
    async fn verify_suspended(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        _for_retirement: bool,
    ) -> layer3_adapter::Result<()> {
        let rows = self.row.lock().await;
        let row = rows.as_ref().ok_or_else(absent)?;
        if row.observation.handle != *handle || row.request != *request || row.pod.is_some() {
            return Err(absent());
        }
        self.calls.push("verify-suspended");
        Ok(())
    }
    async fn resume(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<()> {
        let mut rows = self.row.lock().await;
        let row = rows.as_mut().ok_or_else(absent)?;
        assert_eq!(row.observation.handle, *handle);
        if row.request == *next && row.pod.is_some() {
            self.calls.push("resume-replay");
            return Ok(());
        }
        assert_eq!(row.request, *previous);
        assert!(row.pod.is_none());
        self.calls.push("resume");
        let pod = self.inner.provision(next.clone()).await?;
        let mut observation = self
            .inner
            .inventory()
            .await?
            .into_iter()
            .find(|row| row.handle == pod)
            .unwrap();
        observation.handle = handle.clone();
        *row = Row {
            request: next.clone(),
            pod: Some(pod),
            observation,
        };
        if self.lose_resume.swap(false, Ordering::SeqCst) {
            return Err(absent());
        }
        Ok(())
    }
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.retirement_preflight(&request)?;
        if let Some((transport, target)) = self.retirement_exchange(handle, &request) {
            use layer3_adapter::hosted::HostedControlTransport;
            return transport.exchange(&target, request).await;
        }
        let mut response = self
            .inner
            .exchange(&self.pod(handle).await?, request)
            .await?;
        if let ResponseFrame::RuntimeStatus(status) = &mut response {
            if let Some(owner) = self.retained_home_owner.get() {
                use layer3_adapter::owner_protocol::{SandboxOwnerRecord, SandboxOwnerWatermark};
                // The Home retains the incumbent across boots. The replacement
                // reports that record under its own observed runtime identity.
                status.owner_watermark = Some(SandboxOwnerWatermark {
                    receiver: layer3_adapter::wire::v4::RuntimeIdentity {
                        sandbox_id: status.sandbox_id.clone(),
                        generation: status.generation,
                        home_identity: status.home_identity.clone(),
                        boot_id: status.boot_id.clone(),
                    },
                    record: SandboxOwnerRecord::Present {
                        owner: owner.clone(),
                        retired: false,
                    },
                });
            }
            if let Some(replacement) = self.status_override.lock().unwrap().as_ref() {
                *status = replacement.clone();
            }
        }
        Ok(response)
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.exchange_typed_mutation(handle, request).await
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        authority_fence: u64,
        conversation_id: &str,
        worktree_path: &str,
        settings: HostedAgentOpenSettings,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        self.attach_typed_agent(
            handle,
            (slot, authority_fence),
            conversation_id,
            worktree_path,
            settings,
            updates,
        )
        .await
    }

    async fn probe_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        _: &layer3_adapter::HomeVolumeAttachment,
        owner: &layer3_adapter::owner_protocol::TransportOwner,
    ) -> layer3_adapter::Result<layer3_adapter::RetirementReceiverProbe> {
        self.probe_retirement_fixture(handle, request, owner).await
    }
    async fn challenge_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        _: &layer3_adapter::HomeVolumeAttachment,
        receiver: &layer3_adapter::receiver_failure::RetirementReceiver,
    ) -> layer3_adapter::Result<bool> {
        self.challenge_retirement_fixture(handle, request, receiver)
            .await
    }
    async fn retire_verified(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &layer3_adapter::HomeVolumeAttachment,
        pod: Option<&layer3_adapter::RetirementPod>,
    ) -> layer3_adapter::Result<()> {
        self.retire_verified_fixture(handle, request, home, pod)
            .await
    }
    async fn verify_retired(
        &self,
        handle: &RuntimeHandle,
        home: &layer3_adapter::HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        self.verify_retired_fixture(handle, home).await
    }
    async fn teardown_retained(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.calls.push("delete-retained");
        let client = self.retirement_client.lock().unwrap().clone();
        if let Some(client) = client {
            client.delete(handle).await?;
        }
        if self.deny_teardown.load(Ordering::SeqCst) {
            return Err(absent());
        }
        if self.hold_delete.load(Ordering::SeqCst) {
            return Err(absent());
        }
        self.teardown(handle).await?;
        if self.lose_delete.swap(false, Ordering::SeqCst) {
            return Err(absent());
        }
        Ok(())
    }
    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        let mut rows = self.row.lock().await;
        if let Some(row) = rows.take() {
            self.calls.push("delete-effective");
            if let Some(credentials) = self.gc_credentials.lock().unwrap().as_ref() {
                assert!(
                    credentials.live_keys.lock().unwrap().is_empty(),
                    "physical GC with a live key"
                );
                assert!(
                    credentials.materials.lock().unwrap().is_empty(),
                    "physical GC with custody debt"
                );
                // Provider GC occurs during deletion, independently of release_home and its ACK.
                self.home_destroyed.store(true, Ordering::SeqCst);
            }
            assert_eq!(row.observation.handle, *handle);
            if let Some(pod) = row.pod {
                self.inner.teardown(&pod).await?
            }
        }
        Ok(())
    }
}
