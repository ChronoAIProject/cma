use super::*;

#[async_trait::async_trait]
impl RetainedStartupPolicyControl for UpdateRuntime {
    async fn inspect_retained_startup_policy(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<RetainedStartupPolicyPredecessor> {
        self.verify_suspended_runtime(request).await?;
        let state = self.state.lock().unwrap();
        Ok(RetainedStartupPolicyPredecessor {
            uid: self.controller.clone(),
            resource_version: "2".into(),
            request_sha256: layer3_adapter::provider_request_digest(&(
                &self.sandbox_id,
                state.generation,
                &state.image,
                &self.topology.home_identity,
            ))?,
            home_identity: self.topology.home_identity.clone(),
            image: state.image.clone(),
            generation: state.generation,
            journal_recovery: false,
        })
    }

    async fn upgrade_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest,
        successor: &RuntimeProvisionRequest,
        admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<RuntimeHandle> {
        self.boot().await;
        if self.lose_pod_authority.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::RuntimePodAuthorityLost);
        }
        self.verify_home(request);
        assert_eq!(successor.spec.home_volume, request.spec.home_volume);
        assert_eq!(successor.generation, admission.successor_generation);
        assert_eq!(
            successor.spec.runtime_image.as_deref(),
            Some(admission.target_image)
        );
        assert_eq!(admission.predecessor.uid, self.controller);
        self.upgrade_attempts.fetch_add(1, Ordering::SeqCst);
        let mut state = self.state.lock().unwrap();
        assert!(!state.fenced_launches.contains(admission.operation_id));
        if self.hold_upgrade.load(Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture did not apply the admitted launch".into(),
            ));
        }
        if let Some(key) = state.upgrade_keys.get(&successor.generation) {
            assert_eq!(key, admission.operation_id);
            assert_eq!(state.generation, successor.generation);
        } else {
            assert!(state.suspended);
            assert_eq!(state.generation, admission.predecessor.generation);
            state.suspended = false;
            state.generation = successor.generation;
            state.image = admission.target_image.into();
            state.boot = if state.upgrade_keys.is_empty() {
                "b"
            } else {
                "d"
            }
            .repeat(32);
            state
                .upgrade_keys
                .insert(successor.generation, admission.operation_id.into());
        }
        if self.refuse_upgrade.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Rejected(
                "runtime assignment refused by pod=fixture-pod pod_uid=target-pod exit_code=1 detail={\"error\":\"injected_bad_handshake\"}".into(),
            ));
        }
        if self.lose_upgrade.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture lost upgrade acknowledgement".into(),
            ));
        }
        Ok(self.handle.clone())
    }

    async fn park_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest,
        admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        let predecessor = self.inspect_retained_startup_policy(request).await?;
        assert_eq!(&predecessor, admission.predecessor);
        let mut state = self.state.lock().unwrap();
        assert!(state.suspended);
        assert!(state.park_key.is_none());
        assert_eq!(admission.successor_generation, state.generation + 1);
        assert_ne!(admission.target_image, state.image);
        state.generation = admission.successor_generation;
        state.image = admission.target_image.into();
        state.park_key = Some(admission.operation_id.into());
        if self.lose_park.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture lost the stopped image change acknowledgement".into(),
            ));
        }
        Ok(())
    }

    async fn verify_retained_startup_policy(
        &self,
        _: &RuntimeHandle,
        _: &RetainedStartupPolicyReadback<'_>,
    ) -> Result<RuntimeStartupPolicyObservation> {
        panic!("the image-update path verifies the admitted boot through runtime status")
    }
}
