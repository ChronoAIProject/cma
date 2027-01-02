use cma_sandbox_ops::runtime_mapping::{environment_spec, same_network_policy, sandbox_spec};
use layer2_core::{
    profiles::{EnvironmentVariable, ModelAccess},
    sandbox::{Sandbox, SandboxCredentialSource, SandboxNativePool},
    ServiceId,
};
use layer3_adapter::{
    agent_sandbox::{
        NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin,
        NativePoolPodPolicy, NativePoolSpec, NativeTemplateNetworkPolicy,
    },
    HomeVolumeMode, HomeVolumeReceipt, HomeVolumeScope, RuntimeImage, RUNTIME_CONTRACT_LABEL,
    RUNTIME_CONTRACT_VERSION,
};

const POOL_IMAGE: &str =
    "registry.example/runtime@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const CLAIM_IMAGE: &str =
    "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const CUSTOM_IMAGE: &str =
    "registry.example/runtime@sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn add_pool_home(sandbox: &mut Sandbox) {
    let home = sandbox.lifecycle.home.as_mut().unwrap();
    home.request.policy.mode = HomeVolumeMode::NativeVctFullHomeV2;
    home.request.policy.template_name.clear();
    home.request.policy.template_generation.clear();
    home.request.scope = Some(
        HomeVolumeScope::from_authority(
            "native-vct-empty-v1",
            &["mapping-test", "default", "runtime"],
        )
        .unwrap(),
    );
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                generation: 0,
                cold_canary: false,
                image: RuntimeImage {
                    uri: CLAIM_IMAGE.into(),
                    labels: [
                        (
                            RUNTIME_CONTRACT_LABEL.into(),
                            RUNTIME_CONTRACT_VERSION.to_string(),
                        ),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]
                    .into(),
                },
                cpu_millis: 1_000,
                memory_mib: 2_048,
                home: home.request.policy.clone(),
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "pool".into(),
            uid: "pool-uid".into(),
            template_name: "template".into(),
            template_uid: "template-uid".into(),
            config_sha256: "a".repeat(64),
        },
        home: home.request.clone(),
        runtime_generation: 1,
    };
    let claim = NativePoolClaim {
        name: "claim".into(),
        uid: "claim-uid".into(),
        resource_version: "1".into(),
        sandbox_name: Some("member".into()),
        request: request.clone(),
    };
    let mut native_request = request;
    native_request.pool.spec.image.uri = POOL_IMAGE.into();
    home.native_pool = Some(Box::new(SandboxNativePool {
        request: native_request,
        claim: None,
        cleaned: false,
        cleanup: None,
    }));
    home.receipt = Some(HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin::new(
            claim,
            "member-uid".into(),
            "storage-uid".into(),
        ))),
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-member".into(),
        storage_generation: "storage-uid".into(),
    });
}

#[test]
fn native_and_retained_images_follow_the_exact_authority_order() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let original_runtime = sandbox.runtime.take().unwrap();

    assert!(sandbox_spec(&sandbox, "mapping")
        .unwrap()
        .runtime_image
        .is_none());
    add_pool_home(&mut sandbox);
    assert_eq!(
        sandbox_spec(&sandbox, "mapping")
            .unwrap()
            .runtime_image
            .as_deref(),
        Some(POOL_IMAGE),
    );

    sandbox.profile.content.runtime_image = Some(CUSTOM_IMAGE.into());
    assert_eq!(
        sandbox_spec(&sandbox, "mapping")
            .unwrap()
            .runtime_image
            .as_deref(),
        Some(CUSTOM_IMAGE),
    );
    sandbox.profile.content.runtime_image = None;

    sandbox.lifecycle.home.as_mut().unwrap().native_pool = None;
    assert_eq!(
        sandbox_spec(&sandbox, "mapping")
            .unwrap()
            .runtime_image
            .as_deref(),
        Some(CLAIM_IMAGE),
    );
    sandbox.lifecycle.suspended_runtime = Some(Box::new(original_runtime));
    assert_eq!(
        sandbox_spec(&sandbox, "mapping")
            .unwrap()
            .runtime_image
            .as_deref(),
        Some("image-v1"),
    );
    sandbox.lifecycle.home.as_mut().unwrap().released = true;
    assert!(sandbox_spec(&sandbox, "mapping")
        .unwrap()
        .runtime_image
        .is_none());
}

#[test]
fn tool_endpoint_comes_only_from_the_credential_binding() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    assert!(sandbox_spec(&sandbox, "mapping")
        .unwrap()
        .tool_proxy_url
        .is_none());
    sandbox.credential.source = SandboxCredentialSource::Binding {
        binding_id: "binding".into(),
        tool_endpoint: Some("https://tools.example/path".into()),
    };
    assert_eq!(
        sandbox_spec(&sandbox, "mapping")
            .unwrap()
            .tool_proxy_url
            .as_deref(),
        Some("https://tools.example/path"),
    );
    sandbox.credential.source = SandboxCredentialSource::Binding {
        binding_id: "binding".into(),
        tool_endpoint: None,
    };
    assert!(sandbox_spec(&sandbox, "mapping")
        .unwrap()
        .tool_proxy_url
        .is_none());
    sandbox.credential.source = SandboxCredentialSource::Provided {
        key_sha256: "a".repeat(64),
    };
    assert!(sandbox_spec(&sandbox, "mapping")
        .unwrap()
        .tool_proxy_url
        .is_none());
}

#[test]
fn environment_uses_the_profile_credential_mode() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    sandbox.profile.content.environment_variables = vec![EnvironmentVariable {
        name: "EXAMPLE".into(),
        value: "setting".into(),
    }];
    let reaches = [ServiceId("first".into()), ServiceId("second".into())];
    for (mode, expected) in [
        (ModelAccess::ChronoaiManaged, false),
        (ModelAccess::OwnCredentials, true),
    ] {
        sandbox.profile.content.model_access = mode;
        let spec = environment_spec(&sandbox.id, &sandbox.profile, &reaches, "mapping");
        assert_eq!(spec.own_credential, expected);
        assert_eq!(
            spec.environment.get("EXAMPLE").map(String::as_str),
            Some("setting")
        );
        assert_eq!(spec.reaches, ["first", "second"]);
        assert_eq!(spec.created_by.as_deref(), Some("mapping"));
    }
}

#[test]
fn a_network_policy_agrees_only_with_every_rule_and_its_presence() {
    let policy = |ingress: &str, port: u16, except: serde_json::Value| {
        let rules = serde_json::json!({
            "ingress": [{
                "from": [{"ipBlock": {"cidr": ingress}}],
                "ports": [{"protocol": "TCP", "port": port}]
            }],
            "egress": [{"to": [{"ipBlock": {"cidr": "0.0.0.0/0", "except": except}}]}]
        });
        NativeTemplateNetworkPolicy::parse(&rules.to_string()).unwrap()
    };
    let private = || serde_json::json!(["10.0.0.0/8", "172.16.0.0/12"]);
    let first = policy("10.1.0.0/16", 9090, private());
    assert!(same_network_policy(None, None));
    assert!(!same_network_policy(Some(&first), None));
    assert!(!same_network_policy(None, Some(&first)));
    for (other, same) in [
        (policy("10.1.0.0/16", 9090, private()), true),
        (policy("10.2.0.0/16", 9090, private()), false),
        (policy("10.1.0.0/16", 9091, private()), false),
        (
            policy("10.1.0.0/16", 9090, serde_json::json!(["10.0.0.0/8"])),
            false,
        ),
        (
            policy(
                "10.1.0.0/16",
                9090,
                serde_json::json!(["172.16.0.0/12", "10.0.0.0/8"]),
            ),
            false,
        ),
    ] {
        assert_eq!(same_network_policy(Some(&first), Some(&other)), same);
        assert_eq!(first == other, same);
    }
}
