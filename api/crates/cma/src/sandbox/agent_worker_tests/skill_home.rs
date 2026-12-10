//! Exact persistent-home authority for live skill capability tests.
use super::*;
use layer2_core::sandbox::SandboxHome;
use layer3_adapter::{
    HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeStore,
};
struct Home(HomeVolumeAttachment);
#[async_trait::async_trait]
impl HomeVolumeStore for Home {
    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(vec![self.0.clone()])
    }
    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        panic!("home already allocated")
    }
    async fn verify(&self, home: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert_eq!(home, &self.0);
        Ok(())
    }
    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("skill work cannot remove home storage")
    }
}
pub(super) fn attach(adapter: CodexAdapter, sandbox: &mut Sandbox) -> CodexAdapter {
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture".into(),
            capacity_gib: 64,
            template_name: "fixture-seed".into(),
            template_generation: "generation-one".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-pvc".into(),
        storage_generation: "original-disk".into(),
    })
    .unwrap();
    let adapter = with_bound_home(adapter, &home);
    sandbox.lifecycle.home = Some(Box::new(home));
    adapter
}

/// Bind a retained pooled Home with its exact native-pool claim. A numbered
/// retained Pause stages only such a Home (`retained_operation_fields`). The
/// Home keeps the snapshot-seeded policy the in-memory adapter serves; native
/// full-home runtime inspection has no in-memory backend.
pub(super) fn attach_native_pool(adapter: CodexAdapter, sandbox: &mut Sandbox) -> CodexAdapter {
    use layer2_core::sandbox::SandboxNativePool;
    use layer3_adapter::agent_sandbox::{
        NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolPodPolicy,
        NativePoolSpec,
    };
    use layer3_adapter::{RuntimeImage, RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION};
    const MEMBER: &str = "fixture-member";
    let policy = HomeVolumePolicy {
        mode: Default::default(),
        storage_class: "fixture".into(),
        capacity_gib: 64,
        template_name: "fixture-seed".into(),
        template_generation: "generation-one".into(),
    };
    let mut home = SandboxHome::reserve(&sandbox.id, policy.clone()).unwrap();
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: RuntimeImage {
                    uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                    labels: std::collections::BTreeMap::from([
                        (
                            RUNTIME_CONTRACT_LABEL.into(),
                            RUNTIME_CONTRACT_VERSION.into(),
                        ),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]),
                },
                cpu_millis: 1000,
                memory_mib: 2048,
                home: policy,
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "fixture-pool".into(),
            uid: "fixture-pool-uid".into(),
            template_name: "fixture-template".into(),
            template_uid: "fixture-template-uid".into(),
            config_sha256: "a".repeat(64),
        },
        home: home.request.clone(),
        runtime_generation: 1,
    };
    home.native_pool = Some(Box::new(SandboxNativePool {
        claim: Some(NativePoolClaim {
            request: request.clone(),
            name: "fixture-claim".into(),
            uid: "fixture-claim-uid".into(),
            resource_version: "1".into(),
            sandbox_name: Some(MEMBER.into()),
        }),
        request,
        cleanup: None,
        cleaned: false,
    }));
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        // A pooled Home is the claimed member's volume.
        storage_reference: format!("home-{MEMBER}"),
        storage_generation: "original-disk".into(),
    })
    .unwrap();
    let adapter = with_bound_home(adapter, &home);
    sandbox.lifecycle.home = Some(Box::new(home));
    adapter
}

pub(super) fn with_bound_home(adapter: CodexAdapter, home: &SandboxHome) -> CodexAdapter {
    adapter.with_home_volumes(Arc::new(Home(home.attachment().unwrap())))
}
