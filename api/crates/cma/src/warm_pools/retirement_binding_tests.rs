use super::*;
use layer3_adapter::agent_sandbox::{
    NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup,
    NativePoolConfiguration, NativePoolControl, NativePoolDrain, NativePoolDrainStatus,
    NativePoolRetirement, NativePoolSpec, NativePoolStatus,
};

struct UnboundStore {
    target: Mutex<PoolTarget>,
    calls: Arc<Mutex<Vec<String>>>,
    unbound_scan_conflict: bool,
    fenced_epoch: Option<uuid::Uuid>,
    removed_unbound: AtomicBool,
    definitions_removable: bool,
}

#[async_trait]
impl PoolTargetStore for UnboundStore {
    async fn scan_retirement_drain(
        &self,
        target: &PoolTarget,
        _: &str,
    ) -> Result<RetirementScan, WarmPoolError> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("drain-scan:bound={}", target.binding.is_some()));
        if target.binding.is_none() {
            if self.unbound_scan_conflict {
                return Err(WarmPoolError::Conflict);
            }
            return Ok(RetirementScan::Blocked(PoolFailure::retirement(
                "sandbox_unsettled",
                "target is unbound while sandbox references it",
            )));
        }
        Ok(RetirementScan::Ready {
            drain: NativePoolDrain::default(),
            definitions_removable: self.definitions_removable,
        })
    }
    async fn retirement_homes(
        &self,
        _: &PoolTarget,
        _: &str,
    ) -> Result<Option<Vec<layer3_adapter::HomeVolumeAttachment>>, WarmPoolError> {
        panic!("retire_claimed must not issue a redundant retirement_homes scan");
    }
    async fn begin_retirement(&self, target: &PoolTarget) -> Result<PoolTarget, WarmPoolError> {
        self.calls.lock().unwrap().push("persist-retiring".into());
        let mut stored = self.target.lock().unwrap();
        if !stored.retiring {
            stored.retiring = true;
            stored.target_replicas = 0;
            stored.revision += 1;
        }
        let mut next = stored.clone();
        next.binding = target.binding.clone().or(stored.binding.clone());
        Ok(next)
    }
    async fn bind(&self, _: &PoolTarget, binding: &NativePoolBinding) -> Result<(), WarmPoolError> {
        self.calls.lock().unwrap().push("persist-binding".into());
        self.target.lock().unwrap().binding = Some(binding.clone());
        Ok(())
    }
    async fn pool_creates_fenced(&self, epoch: uuid::Uuid) -> Result<bool, WarmPoolError> {
        self.calls.lock().unwrap().push("check-cutover".into());
        Ok(self.fenced_epoch == Some(epoch))
    }
    async fn remove_unbound_retired(
        &self,
        _: &PoolTarget,
        _: uuid::Uuid,
    ) -> Result<(), WarmPoolError> {
        self.calls.lock().unwrap().push("remove-unbound".into());
        self.removed_unbound.store(true, Ordering::SeqCst);
        let mut stored = self.target.lock().unwrap();
        stored.retired = true;
        Ok(())
    }
    async fn remove_retired(&self, _: &PoolTarget) -> Result<(), WarmPoolError> {
        self.calls.lock().unwrap().push("remove-target".into());
        self.target.lock().unwrap().retired = true;
        Ok(())
    }
    async fn list(&self) -> Result<Vec<PoolTarget>, WarmPoolError> {
        Ok(vec![self.target.lock().unwrap().clone()])
    }
    async fn find(&self, _: &str) -> Result<Option<PoolTarget>, WarmPoolError> {
        Ok(Some(self.target.lock().unwrap().clone()))
    }
    async fn insert(&self, _: PoolTarget) -> Result<PoolTarget, WarmPoolError> {
        unreachable!()
    }
    async fn resize(
        &self,
        _: &str,
        _: &ResizeWarmPoolBody,
        _: bool,
    ) -> Result<PoolTarget, WarmPoolError> {
        unreachable!()
    }
    async fn claim(&self) -> Result<Option<PoolTarget>, WarmPoolError> {
        Ok(Some(self.target.lock().unwrap().clone()))
    }
    async fn finish(&self, _: &PoolTarget, success: bool) -> Result<(), WarmPoolError> {
        self.calls.lock().unwrap().push(format!("finish:{success}"));
        let mut stored = self.target.lock().unwrap();
        stored.error = (!success).then(|| "failed".into());
        if success {
            stored.applied_revision = stored.revision;
        }
        Ok(())
    }
}

struct RecoveryProvider {
    calls: Arc<Mutex<Vec<String>>>,
    binding: Option<NativePoolBinding>,
    removed: bool,
}

#[async_trait]
impl NativePoolControl for RecoveryProvider {
    async fn recover_retirement_binding(
        &self,
        _: &NativePoolConfiguration,
    ) -> layer3_adapter::Result<Option<NativePoolBinding>> {
        self.calls.lock().unwrap().push("recover-binding".into());
        Ok(self.binding.clone())
    }
    async fn begin_retirement(&self, _: &NativePoolBinding) -> layer3_adapter::Result<()> {
        self.calls.lock().unwrap().push("mark-provider".into());
        Ok(())
    }
    async fn retire_pool_outcome(
        &self,
        _: &NativePoolBinding,
        _: &[layer3_adapter::HomeVolumeAttachment],
    ) -> layer3_adapter::Result<NativePoolRetirement> {
        self.calls.lock().unwrap().push("retire-pool".into());
        Ok(if self.removed {
            NativePoolRetirement::Removed
        } else {
            NativePoolRetirement::PendingDrain
        })
    }
    async fn request_spare_drain(
        &self,
        _: &NativePoolBinding,
        _: &NativePoolDrain,
    ) -> layer3_adapter::Result<NativePoolDrainStatus> {
        self.calls.lock().unwrap().push("request-drain".into());
        Ok(NativePoolDrainStatus::Confirmed)
    }
    fn plan(&self, _: &NativePoolSpec) -> layer3_adapter::Result<NativePoolConfiguration> {
        unreachable!()
    }
    async fn configure_planned(
        &self,
        _: &NativePoolConfiguration,
        _: u32,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        unreachable!()
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<NativePoolStatus>> {
        unreachable!()
    }
    async fn resize(
        &self,
        _: &NativePoolBinding,
        _: u32,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        unreachable!()
    }
    async fn claim(&self, _: &NativePoolClaimRequest) -> layer3_adapter::Result<NativePoolClaim> {
        unreachable!()
    }
    async fn observe_claim(&self, _: &NativePoolClaim) -> layer3_adapter::Result<NativePoolClaim> {
        unreachable!()
    }
    async fn adopt_home(
        &self,
        _: &NativePoolClaim,
    ) -> layer3_adapter::Result<layer3_adapter::HomeVolumeAttachment> {
        unreachable!()
    }
    async fn plan_cleanup(
        &self,
        _: &NativePoolCleanup,
    ) -> layer3_adapter::Result<NativePoolCleanup> {
        unreachable!()
    }
    async fn cleanup(&self, _: &NativePoolCleanup) -> layer3_adapter::Result<()> {
        unreachable!()
    }
}

fn sample_binding(plan: &NativePoolConfiguration) -> NativePoolBinding {
    NativePoolBinding {
        spec: plan.spec.clone(),
        pod_policy: plan.pod_policy.clone(),
        name: "pool".into(),
        uid: "pool-uid".into(),
        template_name: "template".into(),
        template_uid: "template-uid".into(),
        config_sha256: plan.config_sha256.clone(),
    }
}

#[tokio::test]
async fn unbound_retiring_target_recovers_binding_before_drain_scan() {
    for conflict in [false, true] {
        let calls = Arc::new(Mutex::new(vec![]));
        let mut original = target();
        original.retiring = true;
        original.target_replicas = 0;
        original.binding = None;
        let binding = sample_binding(&original.plan);
        let store = UnboundStore {
            target: Mutex::new(original.clone()),
            calls: calls.clone(),
            unbound_scan_conflict: conflict,
            fenced_epoch: None,
            removed_unbound: AtomicBool::new(false),
            definitions_removable: false,
        };
        let provider = RecoveryProvider {
            calls: calls.clone(),
            binding: Some(binding.clone()),
            removed: false,
        };
        super::super::super::retirement::retire_claimed(
            &store, &provider, "current", original, None,
        )
        .await
        .unwrap();
        assert_eq!(
            *calls.lock().unwrap(),
            [
                "recover-binding",
                "persist-binding",
                "drain-scan:bound=true",
                "persist-retiring",
                "mark-provider",
                "drain-scan:bound=true",
                "request-drain",
                "finish:true",
            ]
        );
        let saved = store.target.lock().unwrap();
        assert_eq!(saved.binding, Some(binding));
        assert!(saved.error.is_none());
    }
}

#[tokio::test]
async fn unbound_non_retiring_target_recovers_binding_when_scan_blocks_on_missing_binding() {
    for conflict in [false, true] {
        let calls = Arc::new(Mutex::new(vec![]));
        let mut original = target();
        original.retiring = false;
        original.binding = None;
        let binding = sample_binding(&original.plan);
        let store = UnboundStore {
            target: Mutex::new(original.clone()),
            calls: calls.clone(),
            unbound_scan_conflict: conflict,
            fenced_epoch: None,
            removed_unbound: AtomicBool::new(false),
            definitions_removable: true,
        };
        let provider = RecoveryProvider {
            calls: calls.clone(),
            binding: Some(binding.clone()),
            removed: true,
        };
        super::super::super::retirement::retire_claimed(
            &store, &provider, "current", original, None,
        )
        .await
        .unwrap();
        assert_eq!(
            *calls.lock().unwrap(),
            [
                "drain-scan:bound=false",
                "recover-binding",
                "persist-binding",
                "drain-scan:bound=true",
                "persist-retiring",
                "mark-provider",
                "drain-scan:bound=true",
                "retire-pool",
                "remove-target",
            ]
        );
        let saved = store.target.lock().unwrap();
        assert_eq!(saved.binding, Some(binding));
        assert!(saved.retired);
    }
}

#[tokio::test]
async fn unbound_absent_retiring_target_scans_only_once_after_fenced_absence_proof() {
    struct AbsentReadyStore {
        target: Mutex<PoolTarget>,
        calls: Arc<Mutex<Vec<String>>>,
        epoch: uuid::Uuid,
    }
    #[async_trait]
    impl PoolTargetStore for AbsentReadyStore {
        async fn scan_retirement_drain(
            &self,
            _: &PoolTarget,
            _: &str,
        ) -> Result<RetirementScan, WarmPoolError> {
            self.calls.lock().unwrap().push("drain-scan".into());
            Ok(RetirementScan::Ready {
                drain: NativePoolDrain::default(),
                definitions_removable: true,
            })
        }
        async fn pool_creates_fenced(&self, epoch: uuid::Uuid) -> Result<bool, WarmPoolError> {
            self.calls.lock().unwrap().push("check-cutover".into());
            Ok(epoch == self.epoch)
        }
        async fn remove_unbound_retired(
            &self,
            _: &PoolTarget,
            _: uuid::Uuid,
        ) -> Result<(), WarmPoolError> {
            self.calls.lock().unwrap().push("remove-unbound".into());
            self.target.lock().unwrap().retired = true;
            Ok(())
        }
        async fn list(&self) -> Result<Vec<PoolTarget>, WarmPoolError> {
            unreachable!()
        }
        async fn find(&self, _: &str) -> Result<Option<PoolTarget>, WarmPoolError> {
            Ok(Some(self.target.lock().unwrap().clone()))
        }
        async fn insert(&self, _: PoolTarget) -> Result<PoolTarget, WarmPoolError> {
            unreachable!()
        }
        async fn resize(
            &self,
            _: &str,
            _: &ResizeWarmPoolBody,
            _: bool,
        ) -> Result<PoolTarget, WarmPoolError> {
            unreachable!()
        }
        async fn claim(&self) -> Result<Option<PoolTarget>, WarmPoolError> {
            unreachable!()
        }
        async fn bind(&self, _: &PoolTarget, _: &NativePoolBinding) -> Result<(), WarmPoolError> {
            unreachable!()
        }
        async fn finish(&self, _: &PoolTarget, _: bool) -> Result<(), WarmPoolError> {
            unreachable!()
        }
    }

    let epoch = uuid::Uuid::new_v4();
    let calls = Arc::new(Mutex::new(vec![]));
    let mut original = target();
    original.retiring = true;
    original.target_replicas = 0;
    original.binding = None;
    let store = AbsentReadyStore {
        target: Mutex::new(original.clone()),
        calls: calls.clone(),
        epoch,
    };
    let provider = RecoveryProvider {
        calls: calls.clone(),
        binding: None,
        removed: false,
    };
    super::super::super::retirement::retire_claimed(
        &store,
        &provider,
        "current",
        original,
        Some(epoch),
    )
    .await
    .unwrap();
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "check-cutover",
            "recover-binding",
            "drain-scan",
            "remove-unbound",
        ]
    );
    assert!(store.target.lock().unwrap().retired);
}
