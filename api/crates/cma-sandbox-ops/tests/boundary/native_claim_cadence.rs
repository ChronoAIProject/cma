use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};
use std::time::Duration;

use cma_sandbox_ops::home_progress::{next_home, release_home};
use cma_sandbox_ops::native_home_progress::{
    next, next_cleanup, reserve, COLD_CREATE_ALLOCATION, INITIAL_CREATE_ASSIGNMENT,
};
use layer2_core::{
    sandbox::{SandboxHome, SandboxNativePool},
    SandboxId,
};
use layer3_adapter::agent_sandbox::{
    NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup,
    NativePoolConfiguration, NativePoolControl, NativePoolMember, NativePoolSpec, NativePoolStatus,
};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope, HomeVolumeStore,
    ResourceReading, Result, RetainedAgentSettings, RuntimeHandle, RuntimeProvisionRequest,
    SandboxAdapter, SandboxSpec,
};

use cma_sandbox_ops::native_home_progress_rules::*;
use cma_sandbox_ops::runtime_authority_rules::AuthorityField;

#[test]
fn native_home_sandbox_matches_rule() {
    assert!(native_home_sandbox_matches("sandbox", "sandbox"));
    assert!(!native_home_sandbox_matches("sandbox", "another"));
}

#[test]
fn native_home_canary_matches_rule() {
    let image = [
        AuthorityField::Text("registry.example/image"),
        AuthorityField::Count(1),
        AuthorityField::Text("layout"),
        AuthorityField::Text("2"),
    ];
    let changed = [
        AuthorityField::Text("registry.example/image"),
        AuthorityField::Count(1),
        AuthorityField::Text("layout"),
        AuthorityField::Text("1"),
    ];
    assert!(native_home_canary_matches(None, None));
    assert!(native_home_canary_matches(
        Some(&image),
        Some((true, &image))
    ));
    assert!(!native_home_canary_matches(
        Some(&image),
        Some((true, &changed))
    ));
    assert!(!native_home_canary_matches(
        Some(&image),
        Some((false, &image))
    ));
    assert!(!native_home_canary_matches(Some(&image), None));
}

#[test]
fn native_home_reservation_rule() {
    assert_eq!(
        native_home_reservation::<u64>(None),
        Err(NativeHomeReservationError::Missing)
    );
    assert_eq!(native_home_reservation(Some((&7, false, false))), Ok(&7));
    assert_eq!(
        native_home_reservation(Some((&7, true, false))),
        Err(NativeHomeReservationError::Retiring)
    );
    assert_eq!(
        native_home_reservation(Some((&7, false, true))),
        Err(NativeHomeReservationError::Retiring)
    );
}

#[test]
fn native_home_claim_rule() {
    assert_eq!(native_home_claim::<u64>(None), NativeHomeClaim::Create);
    assert_eq!(
        native_home_claim(Some((7, false))),
        NativeHomeClaim::Observe(7)
    );
    assert_eq!(
        native_home_claim(Some((9, true))),
        NativeHomeClaim::Adopt(9)
    );
    assert_eq!(native_home_assigned_claim((9, true)), Some(9));
    assert_eq!(native_home_assigned_claim((7, false)), None);
    assert_eq!(native_home_claim_name("original", true), Some("original"));
    assert_eq!(native_home_claim_name("original", false), None);
    assert_eq!(
        native_home_assignment_event(Some((&9, true, true)), None),
        Some(&9)
    );
    assert_eq!(
        native_home_assignment_event(Some((&9, true, true)), Some("prior")),
        None
    );
    assert_eq!(
        native_home_assignment_event(Some((&9, true, false)), None),
        None
    );
}

#[test]
fn native_home_observation_rules() {
    assert!(native_home_read_due(Some(1)));
    assert!(!native_home_read_due(Some(0)));
    assert!(!native_home_read_due(None));
    assert_eq!(
        native_home_wait(true, 999),
        NativeHomeWait::AfterResponse(250)
    );
    assert_eq!(
        native_home_wait(false, 999),
        NativeHomeWait::FromStart {
            delay_ms: 999,
            next_ms: 1_998
        }
    );
    assert_eq!(
        native_home_wait(false, 1_001),
        NativeHomeWait::FromStart {
            delay_ms: 1_001,
            next_ms: 2_000
        }
    );
}

#[test]
fn native_home_cleanup_rules() {
    let exact = [AuthorityField::Present, AuthorityField::Text("claim")];
    let foreign = [AuthorityField::Present, AuthorityField::Text("another")];
    assert_eq!(native_home_cleanup_target(Some((&7, false))), Some(&7));
    assert_eq!(native_home_cleanup_target(Some((&7, true))), None);
    assert_eq!(native_home_cleanup_target::<u64>(None), None);
    assert!(native_home_cleanup_committed(Some(&exact), &exact));
    assert!(!native_home_cleanup_committed(Some(&exact), &foreign));
    assert!(!native_home_cleanup_committed(None, &exact));
}

struct NativeHomeProvider {
    attachment: HomeVolumeAttachment,
    selected: NativePoolBinding,
    extension: NativePoolCleanup,
    calls: Mutex<Vec<&'static str>>,
    pending_once: AtomicBool,
    volume_store: bool,
    fail_remove: AtomicBool,
    reads: Mutex<Vec<tokio::time::Instant>>,
}

impl NativeHomeProvider {
    fn record(&self, effect: &'static str) {
        self.calls.lock().unwrap().push(effect);
    }

    fn take_calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for NativeHomeProvider {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn provision(&self, _: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("Home progression does not provision the runtime")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        panic!("Home progression does not reconnect an Agent")
    }

    async fn resources(&self, _: &RuntimeHandle) -> Result<ResourceReading> {
        panic!("Home progression does not read resources")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("Home progression does not tear down a runtime")
    }

    async fn reserve_home_request(
        &self,
        request: &RuntimeProvisionRequest,
        home: &HomeVolumeRequest,
    ) -> Result<HomeVolumeRequest> {
        self.record("reserve");
        assert!(request.native_allocation_key.is_some());
        Ok(home.clone())
    }

    async fn select_native_pool(
        &self,
        _: &RuntimeProvisionRequest,
        _: &HomeVolumeRequest,
    ) -> Result<Option<NativePoolBinding>> {
        self.record("select");
        Ok(Some(self.selected.clone()))
    }

    fn native_pools_for_home(
        &self,
        _: &HomeVolumeRequest,
    ) -> Result<Option<&dyn NativePoolControl>> {
        self.record("pool");
        Ok(Some(self))
    }
    fn home_volumes(&self) -> Option<&dyn HomeVolumeStore> {
        self.record("store");
        self.volume_store.then_some(self as &dyn HomeVolumeStore)
    }
}

#[async_trait::async_trait]
impl HomeVolumeStore for NativeHomeProvider {
    async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
        panic!("Home progression does not read storage inventory")
    }

    async fn prepare(&self, _: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
        panic!("fixture uses the original native Home")
    }

    async fn verify(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        self.record("verify");
        assert_eq!(attachment, &self.attachment);
        Ok(())
    }

    async fn remove_captures(&self, attachment: &HomeVolumeAttachment) -> Result<()> {
        self.record("captures");
        assert_eq!(attachment, &self.attachment);
        Ok(())
    }

    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> Result<()> {
        self.record("remove");
        assert_eq!(request, &self.attachment.request);
        assert_eq!(receipt, Some(&self.attachment.receipt));
        if self.fail_remove.load(Ordering::SeqCst) {
            Err(AdapterError::Unavailable("test remove failure".into()))
        } else {
            Ok(())
        }
    }
}

#[async_trait::async_trait]
impl NativePoolControl for NativeHomeProvider {
    fn plan(&self, _: &NativePoolSpec) -> Result<NativePoolConfiguration> {
        panic!("Home progression does not configure pools")
    }

    async fn configure_planned(
        &self,
        _: &NativePoolConfiguration,
        _: u32,
    ) -> Result<NativePoolStatus> {
        panic!("Home progression does not configure pools")
    }

    async fn inventory(&self) -> Result<Vec<NativePoolStatus>> {
        panic!("Home progression does not query fleet inventory")
    }

    async fn resize(&self, _: &NativePoolBinding, _: u32) -> Result<NativePoolStatus> {
        panic!("Home progression does not resize pools")
    }

    async fn claim(&self, expected: &NativePoolClaimRequest) -> Result<NativePoolClaim> {
        self.record("claim");
        let mut observed = self.extension.claim.clone().unwrap();
        assert_eq!(expected, &observed.request);
        observed.sandbox_name = None;
        Ok(observed)
    }

    async fn claim_named(
        &self,
        expected: &NativePoolClaimRequest,
        name: &str,
    ) -> Result<NativePoolClaim> {
        self.record("named");
        let mut observed = self.extension.claim.clone().unwrap();
        assert_eq!(expected, &observed.request);
        assert_eq!(
            name,
            layer2_core::operation_keys::DeterministicKeyTree::runtime_allocation_name(
                &expected.home.sandbox_id,
            )
        );
        observed.sandbox_name = None;
        Ok(observed)
    }

    async fn observe_claim(&self, original: &NativePoolClaim) -> Result<NativePoolClaim> {
        self.record("observe");
        assert_eq!(original.uid, "claim-uid");
        assert_eq!(original.sandbox_name, None);
        self.reads.lock().unwrap().push(tokio::time::Instant::now());
        let mut observed = self.extension.claim.clone().unwrap();
        if self.pending_once.swap(false, Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(100)).await;
            observed.sandbox_name = None;
        }
        Ok(observed)
    }

    async fn adopt_home(&self, original: &NativePoolClaim) -> Result<HomeVolumeAttachment> {
        self.record("adopt");
        assert_eq!(Some(original), self.extension.claim.as_ref());
        Ok(self.attachment.clone())
    }

    async fn plan_cleanup(&self, original: &NativePoolCleanup) -> Result<NativePoolCleanup> {
        self.record("plan");
        assert_eq!(original.request, self.extension.request);
        assert_eq!(original.claim, self.extension.claim);
        Ok(self.extension.clone())
    }

    async fn cleanup(&self, original: &NativePoolCleanup) -> Result<()> {
        self.record("cleanup");
        assert_eq!(original, &self.extension);
        Ok(())
    }
}

fn fixture() -> (SandboxHome, NativeHomeProvider) {
    let attachment = super::home_retirement::attachment();
    let claim = attachment
        .receipt
        .native_authority
        .as_ref()
        .unwrap()
        .claim
        .clone();
    let provider = NativeHomeProvider {
        attachment: attachment.clone(),
        selected: claim.request.pool.clone(),
        extension: NativePoolCleanup {
            request: claim.request.clone(),
            claim: Some(claim.clone()),
            members: vec![
                NativePoolMember::new("member".into(), "member-uid".into(), Some("pvc-uid".into())),
                NativePoolMember::new("other".into(), "other-uid".into(), None),
            ],
        },
        calls: Mutex::new(Vec::new()),
        pending_once: AtomicBool::new(false),
        volume_store: true,
        fail_remove: AtomicBool::new(false),
        reads: Mutex::new(Vec::new()),
    };
    let home = SandboxHome {
        request: attachment.request,
        receipt: None,
        released: false,
        native_pool: Some(Box::new(SandboxNativePool {
            request: claim.request.clone(),
            claim: Some(claim),
            cleanup: None,
            cleaned: false,
        })),
    };
    (home, provider)
}

#[tokio::test]
async fn native_home_canary_matches_exact_image_and_labels() {
    let (mut home, mut provider) = fixture();
    home.native_pool = None;
    provider.selected.spec.cold_canary = true;
    let mut request = RuntimeProvisionRequest::new(
        7,
        SandboxSpec {
            sandbox_id: "another".into(),
            ..SandboxSpec::default()
        },
    );
    let rejected = reserve(&provider, &request, home.clone()).await;
    assert!(
        matches!(rejected, Err(AdapterError::Rejected(message)) if message == "home reservation names a different Sandbox")
    );
    assert!(provider.take_calls().is_empty());

    request.spec.sandbox_id = home.request.sandbox_id.clone();
    let original_image = provider.selected.spec.image.clone();
    request.native_canary_image = Some(original_image.clone());
    provider
        .selected
        .spec
        .image
        .labels
        .insert("test-label".into(), "unrequested".into());
    let rejected = reserve(&provider, &request, home.clone()).await;
    assert!(
        matches!(rejected, Err(AdapterError::Rejected(message)) if message == "canary Sandbox native pool does not match its exact image")
    );
    assert_eq!(provider.take_calls(), ["reserve", "select"]);

    provider.selected.spec.image = original_image;
    let reserved = reserve(&provider, &request, home.clone()).await.unwrap();
    let pool = reserved.native_pool.unwrap();
    assert_eq!(pool.request.pool, provider.selected);
    assert_eq!(pool.request.home, home.request);
    assert_eq!(pool.request.runtime_generation, 7);
    assert_eq!(pool.claim, None);
    assert_eq!(provider.take_calls(), ["reserve", "select"]);
}

#[tokio::test]
async fn native_home_authority_checks_the_original_request_and_cleanup() {
    let (mut home, mut provider) = fixture();
    provider.attachment.request.scope =
        Some(HomeVolumeScope::from_authority("native", &["another"]).unwrap());
    let rejected = next(&provider, &home).await;
    assert!(
        matches!(rejected, Err(AdapterError::Rejected(message)) if message == "native claim returned another home allocation")
    );
    assert_eq!(provider.take_calls(), ["pool", "adopt"]);

    let mut reversed = provider.extension.clone();
    reversed.members.reverse();
    home.native_pool.as_mut().unwrap().cleanup = Some(reversed);
    let planned = next_cleanup(&provider, &home).await.unwrap().unwrap();
    let pool = planned.native_pool.as_ref().unwrap();
    assert_eq!(pool.cleanup.as_ref(), Some(&provider.extension));
    assert!(!pool.cleaned);
    assert_eq!(provider.take_calls(), ["pool", "plan"]);

    let cleaned = next_cleanup(&provider, &planned).await.unwrap().unwrap();
    assert!(cleaned.native_pool.as_ref().unwrap().cleaned);
    assert_eq!(provider.take_calls(), ["pool", "plan", "cleanup"]);
    assert!(next_cleanup(&provider, &cleaned).await.unwrap().is_none());
    assert!(provider.take_calls().is_empty());
}

#[tokio::test(start_paused = true)]
async fn native_home_assignment_keeps_scope_and_cadence() {
    let (mut home, provider) = fixture();
    home.native_pool.as_mut().unwrap().claim = None;
    let created = next(&provider, &home).await.unwrap().unwrap();
    let claim = created
        .native_pool
        .as_ref()
        .unwrap()
        .claim
        .as_ref()
        .unwrap();
    assert_eq!(claim.sandbox_name, None);
    assert_eq!(provider.take_calls(), ["pool", "claim"]);
    let named = COLD_CREATE_ALLOCATION
        .scope((), next(&provider, &home))
        .await
        .unwrap();
    assert_eq!(named.as_ref(), Some(&created));
    assert_eq!(provider.take_calls(), ["pool", "named"]);

    provider.pending_once.store(true, Ordering::SeqCst);
    let assigned = next(&provider, &created).await.unwrap().unwrap();
    assert_eq!(
        assigned.native_pool.as_ref().unwrap().claim,
        provider.extension.claim
    );
    assert_eq!(provider.take_calls(), ["pool", "observe", "observe"]);
    let ordinary = std::mem::take(&mut *provider.reads.lock().unwrap());
    assert_eq!(ordinary[1] - ordinary[0], Duration::from_millis(250));

    provider.pending_once.store(true, Ordering::SeqCst);
    let initial = INITIAL_CREATE_ASSIGNMENT
        .scope(true, next(&provider, &created))
        .await
        .unwrap();
    assert_eq!(initial.as_ref(), Some(&assigned));
    assert_eq!(provider.take_calls(), ["pool", "observe", "observe"]);
    let initial = std::mem::take(&mut *provider.reads.lock().unwrap());
    assert_eq!(initial[1] - initial[0], Duration::from_millis(350));

    let adopted = next(&provider, &assigned).await.unwrap().unwrap();
    assert_eq!(adopted.receipt.as_ref(), Some(&provider.attachment.receipt));
    assert_eq!(provider.take_calls(), ["pool", "adopt"]);
}

#[test]
fn home_progress_admission_rule() {
    assert_eq!(
        home_progress_admission(true, Some((true, true))),
        Err(HomeProgressRefusal::Released)
    );
    assert_eq!(
        home_progress_admission(false, Some((false, true))),
        Err(HomeProgressRefusal::NativeRetiring)
    );
    assert_eq!(
        home_progress_admission(false, Some((true, false))),
        Err(HomeProgressRefusal::NativeRetiring)
    );
    assert_eq!(home_progress_admission(false, Some((false, false))), Ok(()));
    assert_eq!(
        home_progress_effect(Some(7), true),
        HomeProgressEffect::Verify(7)
    );
    assert_eq!(
        home_progress_effect::<u64>(None, true),
        HomeProgressEffect::AdvanceNative
    );
    assert_eq!(
        home_progress_effect::<u64>(None, false),
        HomeProgressEffect::Prepare
    );
}

#[test]
fn home_release_effect_rule() {
    assert_eq!(
        home_release_effect(true, Some(false)),
        HomeReleaseEffect::Complete
    );
    assert_eq!(
        home_release_effect(false, Some(false)),
        HomeReleaseEffect::CleanupPending
    );
    assert_eq!(
        home_release_effect(false, Some(true)),
        HomeReleaseEffect::Remove
    );
    assert_eq!(home_release_effect(false, None), HomeReleaseEffect::Remove);
}

#[tokio::test]
async fn home_progress_preserves_store_resolution_order() {
    let (mut home, mut provider) = fixture();
    let owner = SandboxId(home.request.sandbox_id.clone());
    assert_eq!(
        next_home(&provider, &owner, None, None).await.unwrap(),
        None
    );
    assert!(provider.take_calls().is_empty());

    provider.volume_store = false;
    let result = next_home(&provider, &owner, Some(&home), None).await;
    assert!(
        matches!(result, Err(AdapterError::Unsupported(message)) if message == "durable home storage is not configured")
    );
    assert_eq!(provider.take_calls(), ["store"]);

    provider.volume_store = true;
    home.receipt = Some(provider.attachment.receipt.clone());
    assert_eq!(
        next_home(&provider, &owner, Some(&home), None)
            .await
            .unwrap(),
        None
    );
    assert_eq!(provider.take_calls(), ["store", "verify"]);

    home.receipt = None;
    home.native_pool.as_mut().unwrap().cleanup = Some(provider.extension.clone());
    let result = next_home(&provider, &owner, Some(&home), None).await;
    assert!(
        matches!(result, Err(AdapterError::Rejected(message)) if message == "native home is already retiring")
    );
    assert!(provider.take_calls().is_empty());

    home.native_pool.as_mut().unwrap().cleaned = true;
    home.released = true;
    let result = next_home(&provider, &owner, Some(&home), None).await;
    assert!(
        matches!(result, Err(AdapterError::Rejected(message)) if message == "released home cannot be provisioned again")
    );
    assert!(provider.take_calls().is_empty());
}

#[tokio::test]
async fn home_release_waits_for_cleanup_and_removes_captures_first() {
    let (mut home, provider) = fixture();
    home.receipt = Some(provider.attachment.receipt.clone());
    let result = release_home(&provider, &mut home).await;
    assert!(
        matches!(result, Err(AdapterError::Rejected(message)) if message == "native claim and Pod cleanup must finish before home release")
    );
    assert!(provider.take_calls().is_empty());

    let native = home.native_pool.as_mut().unwrap();
    native.cleanup = Some(provider.extension.clone());
    native.cleaned = true;
    provider.fail_remove.store(true, Ordering::SeqCst);
    assert!(
        matches!(release_home(&provider, &mut home).await, Err(AdapterError::Unavailable(message)) if message == "test remove failure")
    );
    assert!(!home.released);
    assert_eq!(provider.take_calls(), ["store", "captures", "remove"]);

    provider.fail_remove.store(false, Ordering::SeqCst);
    release_home(&provider, &mut home).await.unwrap();
    assert!(home.released);
    assert_eq!(provider.take_calls(), ["store", "captures", "remove"]);
    release_home(&provider, &mut home).await.unwrap();
    assert!(provider.take_calls().is_empty());
}
