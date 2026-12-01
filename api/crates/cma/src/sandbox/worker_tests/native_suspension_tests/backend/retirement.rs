use super::*;
use layer3_adapter::hosted::HostedMutation;

#[derive(Default)]
pub(in super::super) struct RetirementProbePause {
    pub entered: Notify,
    pub release: Notify,
}

impl NativeBackend {
    pub(super) fn record_agent_receiver_mutation(&self, request: &HostedMutation) {
        let operation = match request {
            HostedMutation::OpenComplete(_) => "agent-receiver:open",
            HostedMutation::RestoreAndReopen(_) => "agent-receiver:batch-reopen",
            HostedMutation::Restart(_) => "agent-receiver:restart",
            HostedMutation::Stop(_) => "agent-receiver:stop",
            HostedMutation::PurgeSlot(_) => "agent-receiver:purge",
            _ => return,
        };
        self.calls.push(operation);
    }

    pub(super) fn record_agent_receiver_attachment(&self) {
        self.calls.push("agent-receiver:attach");
    }

    pub(in super::super) fn agent_receiver_calls(&self) -> Vec<String> {
        self.calls
            .snapshot()
            .into_iter()
            .filter(|call| call.starts_with("agent-receiver:"))
            .collect()
    }

    pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn observe_terminating(
        &self,
        sandbox: &Sandbox,
    ) {
        let binding = sandbox.runtime.as_ref().unwrap();
        let mut row = self.row.lock().await;
        assert!(row.is_none());
        *row = Some(Row {
            request: ProviderSandboxRequest {
                image: layer3_adapter::provider::ProviderImage {
                    uri: binding.runtime_version.clone(),
                },
                entrypoint: Vec::new(),
                env: Default::default(),
                resource_limits: Default::default(),
                timeout: None,
                metadata: Default::default(),
                volumes: Vec::new(),
                funded_until: None,
            },
            pod: None,
            observation: RuntimeObservation {
                sandbox_id: sandbox.id.to_string(),
                generation: binding.provision_generation.unwrap(),
                handle: RuntimeHandle::new(&binding.runtime_id),
                image_sha256: "a".repeat(43),
                spec_fingerprint: "b".repeat(43),
                runtime_contract: "fixture".into(),
                lifecycle: layer3_adapter::RuntimeLifecycle {
                    state: "terminating".into(),
                    reason: None,
                },
            },
        });
    }

    pub(super) fn retirement_preflight(
        &self,
        request: &RequestFrame,
    ) -> layer3_adapter::Result<()> {
        if matches!(request, RequestFrame::RuntimeStatus(_))
            && self.fail_retirement_status_preflight.load(Ordering::SeqCst)
        {
            return Err(layer3_adapter::AdapterError::Unavailable(
                "runtime assignment retired during inspection".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn retirement_exchange(
        &self,
        handle: &RuntimeHandle,
        request: &RequestFrame,
    ) -> Option<(
        Arc<layer3_adapter::hosted::ProviderHostedControlTransport>,
        RuntimeHandle,
    )> {
        if !matches!(request, RequestFrame::RuntimeStatus(_)) {
            return None;
        }
        let transport = self.inspection_transport.lock().unwrap().clone()?;
        Some((transport, handle.clone()))
    }

    pub(super) fn retirement_mutation(
        &self,
        request: &HostedMutation,
    ) -> Option<(
        Arc<layer3_adapter::hosted::ProviderHostedControlTransport>,
        RuntimeHandle,
    )> {
        if !matches!(request, HostedMutation::Stop(_)) {
            return None;
        }
        let transport = self.close_transport.lock().unwrap().clone()?;
        self.calls.push("receiver-close-attempt");
        Some((transport, RuntimeHandle::new("local-runtime")))
    }

    pub(super) async fn probe_retirement_fixture(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        owner: &layer3_adapter::owner_protocol::TransportOwner,
    ) -> layer3_adapter::Result<layer3_adapter::RetirementReceiverProbe> {
        let receiver = layer3_adapter::receiver_failure::RetirementReceiver {
            runtime: handle.clone(),
            owner: owner.clone(),
            pod: layer3_adapter::RetirementPod {
                uid: super::super::retirement_case6::records::pod().uid,
                container_id: None,
                restart_count: None,
            },
        };
        use layer3_adapter::RetirementReceiverProbe;
        if self
            .challenge_retirement_fixture(handle, request, &receiver)
            .await?
        {
            Ok(RetirementReceiverProbe::Unreachable(receiver.pod))
        } else {
            Ok(RetirementReceiverProbe::Reachable(receiver.pod))
        }
    }

    pub(super) fn check_retirement_fixture_pod(
        &self,
        pod: &layer3_adapter::RetirementPod,
    ) -> layer3_adapter::Result<()> {
        let expected = super::super::retirement_case6::records::pod();
        if pod.uid != expected.uid
            || (!pod.is_uid_only() && *pod != expected)
            || self.retirement_incarnation.load(Ordering::SeqCst) != 0
        {
            return Err(layer3_adapter::AdapterError::Rejected(
                "receiver changed".into(),
            ));
        }
        Ok(())
    }

    pub(super) async fn challenge_retirement_fixture(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        receiver: &layer3_adapter::receiver_failure::RetirementReceiver,
    ) -> layer3_adapter::Result<bool> {
        self.check_retirement_fixture_pod(&receiver.pod)?;
        if self
            .row
            .lock()
            .await
            .as_ref()
            .is_some_and(|row| row.observation.lifecycle.state == "suspended")
        {
            return Err(absent());
        }
        if &receiver.runtime != handle || self.request().await.metadata != request.metadata {
            return Err(layer3_adapter::AdapterError::Rejected(
                "runtime changed".into(),
            ));
        }
        let pause = self.retirement_probe_pause.lock().unwrap().take();
        if let Some(pause) = pause {
            pause.entered.notify_one();
            pause.release.notified().await;
        }
        let url = self
            .retirement_receiver_url
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(absent)?;
        let response = reqwest::Client::new()
            .post(format!(
                "{url}/runtime/agents/{}/manager-ownership/challenge",
                receiver.owner.agent_id
            ))
            .header("OPEN-SANDBOX-API-KEY", "local-fixture-only")
            .json(&receiver.owner)
            .send()
            .await
            .map_err(|_| absent())?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            Ok(true)
        } else if response.status().is_success() {
            Ok(false)
        } else {
            Err(absent())
        }
    }

    pub(super) async fn retire_verified_fixture(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &layer3_adapter::HomeVolumeAttachment,
        pod: Option<&layer3_adapter::RetirementPod>,
    ) -> layer3_adapter::Result<()> {
        if let Some(pod) = pod {
            self.check_retirement_fixture_pod(pod)?;
        } else {
            if self
                .row
                .lock()
                .await
                .as_ref()
                .is_none_or(|row| row.observation.lifecycle.state != "suspended")
            {
                return Err(absent());
            }
            self.calls.push("retire-suspended");
        }
        self.calls.push("retire-alternative");
        let homes = self
            .retirement_home
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(absent)?;
        homes.verify(home).await?;
        {
            let rows = self.row.lock().await;
            if let Some(row) = rows.as_ref() {
                if row.observation.handle != *handle || row.request != *request {
                    return Err(layer3_adapter::AdapterError::Rejected(
                        "fixture retirement identity changed".into(),
                    ));
                }
            }
        }
        self.teardown_retained(handle).await
    }
    pub(super) async fn verify_retired_fixture(
        &self,
        _: &RuntimeHandle,
        _: &layer3_adapter::HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        self.calls.push("verify-retired");
        if self.hold_finality.load(Ordering::SeqCst) || self.row.lock().await.is_some() {
            return Err(absent());
        }
        Ok(())
    }
}
