use std::collections::BTreeMap;

use layer3_adapter::{
    agent_sandbox::{
        v2_claim_name, NativePoolBinding, NativePoolClaim, NativePoolClaimRequest,
        NativePoolHomeOrigin, NativePoolPodPolicy, NativePoolSpec,
    },
    provider_request_digest,
    runtime_bootstrap::{RUNTIME_BOOTSTRAP_LABEL, RUNTIME_BOOTSTRAP_VERSION},
    AdapterError, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, RuntimeImage,
    RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
};

const NAMESPACE: &str = "home-fixture";
const CONTROLLER: &str = "home-controller";
const SANDBOX: &str = "sbx_one";

fn origin() -> NativePoolHomeOrigin {
    let home = HomeVolumeRequest {
        scope: None,
        volume_id: "home-one".into(),
        sandbox_id: SANDBOX.into(),
        policy: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "home-fixture".into(),
            capacity_gib: 4,
            template_name: "home-seed".into(),
            template_generation: "home-seed-uid".into(),
        },
    };
    let spec = NativePoolSpec {
        cold_canary: false,
        generation: 0,
        image: RuntimeImage {
            uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
            labels: BTreeMap::from([
                (
                    RUNTIME_CONTRACT_LABEL.into(),
                    RUNTIME_CONTRACT_VERSION.into(),
                ),
                (
                    RUNTIME_BOOTSTRAP_LABEL.into(),
                    RUNTIME_BOOTSTRAP_VERSION.to_string(),
                ),
            ]),
        },
        cpu_millis: 750,
        memory_mib: 1536,
        home: home.policy.clone(),
    };
    let pod_policy = NativePoolPodPolicy {
        runtime_class: None,
        service_account: "home-service".into(),
        image_pull_secrets: vec![],
        template_network_policy: None,
        fs_group_change_policy: None,
    };
    let digest = provider_request_digest(&(
        "native-pool-v1",
        NAMESPACE,
        CONTROLLER,
        &pod_policy.runtime_class,
        &pod_policy.service_account,
        &pod_policy.image_pull_secrets,
        &spec,
    ))
    .unwrap();
    let pool = NativePoolBinding {
        spec,
        pod_policy,
        name: format!("cma-pool-{}", &digest[..48]),
        uid: "pool-uid".into(),
        template_name: format!("cma-template-{}", &digest[..48]),
        template_uid: "template-uid".into(),
        config_sha256: digest,
    };
    let request = NativePoolClaimRequest {
        pool,
        home,
        runtime_generation: 1,
    };
    let claim = NativePoolClaim {
        request,
        name: v2_claim_name(CONTROLLER, SANDBOX, 1),
        uid: "claim-uid".into(),
        resource_version: "7".into(),
        sandbox_name: Some("assigned-member".into()),
    };
    NativePoolHomeOrigin::new(claim, "sandbox-uid".into(), "pvc-uid".into())
}

#[test]
fn native_home_requires_its_exact_retained_allocation() {
    let original = origin();
    let request = &original.claim.request.home;
    let validate =
        |origin: &NativePoolHomeOrigin| origin.validate_for(NAMESPACE, CONTROLLER, request);
    assert_eq!(validate(&original), Ok(()));
    assert_eq!(
        original.storage_reference().unwrap(),
        "home-assigned-member"
    );

    let legacy_digest = provider_request_digest(&(CONTROLLER, SANDBOX, 1u64)).unwrap();
    let mut legacy = original.clone();
    legacy.claim.name = format!("cma-claim-{}", &legacy_digest[..48]);
    assert_eq!(validate(&legacy), Ok(()));

    let differences: [(&str, fn(&mut NativePoolHomeOrigin)); 9] = [
        ("Home", |origin| {
            origin.claim.request.home.volume_id = "other-home".into()
        }),
        ("digest", |origin| {
            origin.claim.request.pool.config_sha256 = "b".repeat(64)
        }),
        ("claim name", |origin| {
            origin.claim.name = "other-claim".into()
        }),
        ("resource version", |origin| {
            origin.claim.resource_version.clear()
        }),
        ("claim UID", |origin| origin.claim.uid = "Invalid".into()),
        ("Sandbox UID", |origin| {
            origin.sandbox_uid = "Invalid".into()
        }),
        ("PVC UID", |origin| origin.pvc_uid = "Invalid".into()),
        ("pool name", |origin| {
            origin.claim.request.pool.name = "other-pool".into()
        }),
        ("template name", |origin| {
            origin.claim.request.pool.template_name = "other-template".into()
        }),
    ];
    let allocation_refusal =
        AdapterError::Rejected("native home origin does not match its allocation".into());
    for (field, change) in differences {
        let mut invalid = original.clone();
        change(&mut invalid);
        assert_eq!(
            validate(&invalid),
            Err(allocation_refusal.clone()),
            "{field}"
        );
    }

    let mut unassigned = original.clone();
    unassigned.claim.sandbox_name = None;
    assert_eq!(
        validate(&unassigned),
        Err(AdapterError::Rejected(
            "native home has no assigned Sandbox".into()
        ))
    );
    unassigned.pvc_uid.clear();
    assert_eq!(validate(&unassigned), Err(allocation_refusal));
    unassigned.claim.request.pool.config_sha256.clear();
    assert_eq!(
        validate(&unassigned),
        Err(AdapterError::Rejected(
            "invalid native pool claim authority".into()
        ))
    );
}

#[test]
fn home_receipt_matches_its_original_request() {
    let home = origin().claim.request.home;
    let receipt = HomeVolumeReceipt {
        volume_id: home.volume_id.clone(),
        request_sha256: home.computed_sha256(),
        storage_reference: "home-fixture".into(),
        storage_generation: "volume-uid".into(),
        native_authority: None,
    };
    assert_eq!(receipt.validate_for(&home), Ok(()));
    let mut changed = home.clone();
    changed.sandbox_id = "other-sandbox".into();
    assert_eq!(
        receipt.validate_for(&changed),
        Err(AdapterError::Rejected(
            "home storage receipt does not match its allocation".into()
        ))
    );
}
