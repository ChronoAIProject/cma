use cma_sandbox_ops::runtime_mapping::{environment_spec, sandbox_spec};
use layer2_core::{
    profiles::{EnvironmentVariable, ModelAccess},
    sandbox::{Sandbox, SandboxCredentialSource, SandboxNativePool},
    ServiceId,
};
use layer3_adapter::{
    agent_sandbox::{
        NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin,
        NativePoolPodPolicy, NativePoolSpec,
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
    let entries = [("A", (3, "earlier")), ("A", (7, "winner")), ("A", (7, "tie")), ("B", (1, "next"))];
    assert_eq!(cma_sandbox_ops::runtime_key_order::latest_key_run(&entries, 0), (1, 3));
    assert_eq!(cma_sandbox_ops::runtime_key_order::latest_key_run(&entries, 3), (3, 4));
    let (mut sandbox, _) = super::runtime_authority_fixture();
    sandbox.profile.content.environment_variables = vec![
        EnvironmentVariable {
            name: "EXAMPLE".into(),
            value: "overridden".into(),
        },
        EnvironmentVariable {
            name: "ALPHA".into(),
            value: "prefix".into(),
        },
        EnvironmentVariable {
            name: "EXAMPLE".into(),
            value: "setting".into(),
        },
    ];
    sandbox.profile.content.cpu_millis = 1777;
    sandbox.profile.content.memory_mib = 1536;
    sandbox.profile.content.runtime_image = Some("profile-image".into());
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
        assert_eq!(
            spec.environment
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["ALPHA", "EXAMPLE"]
        );
        assert_eq!(
            spec.environment.get("ALPHA").map(String::as_str),
            Some("prefix")
        );
        assert_eq!(spec.sandbox_id, sandbox.id.as_str());
        assert_eq!(spec.capacity.cpu_millis, sandbox.profile.content.cpu_millis);
        assert_eq!(spec.capacity.memory_mib, sandbox.profile.content.memory_mib);
        assert_eq!(spec.runtime_image, sandbox.profile.content.runtime_image);
        assert_eq!(spec.created_by.as_deref(), Some("mapping"));
        let defaults = layer3_adapter::SandboxSpec::default();
        assert_eq!(spec.home_directory, defaults.home_directory);
        assert_eq!(spec.supervisor_program, defaults.supervisor_program);
        assert_eq!(spec.timeout_seconds, defaults.timeout_seconds);
        assert_eq!(
            spec.retained_journal_recovery,
            defaults.retained_journal_recovery
        );
        assert_eq!(spec.home_volume, defaults.home_volume);
        assert_eq!(spec.tool_proxy_url, defaults.tool_proxy_url);
        assert_eq!(spec.created_by.as_deref(), Some("mapping"));
    }
}
