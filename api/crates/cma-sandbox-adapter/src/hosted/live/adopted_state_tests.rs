use super::{adopted_home_fields, HostedAdapter, RuntimeHandle, RuntimeState};
use crate::agent_sandbox::native::NativeTemplateNetworkPolicy;
use crate::codex::{CodexAdapter, CodexSandboxSpec};
use crate::hosted::live::deployment::ProviderIdentity;
use crate::{AdapterError, HomeVolumeAttachment};
use cma_sandbox_contract::native_authority::same_claim_fields;
use serde_json::{json, Value};

pub(in crate::hosted::live::adapter) fn home_fixture() -> HomeVolumeAttachment {
    let policy = json!({"mode":"native_vct_empty_v1","storage_class":"storage","capacity_gib":64});
    let home_request = json!({
        "volume_id": "home-fixture", "sandbox_id": "sandbox-fixture",
        "policy": policy, "scope": "a".repeat(64)
    });
    let network = json!({
        "ingress": [
            {"from": [{"ipBlock": {"cidr": "10.20.0.0/16"}}], "ports": [{"protocol": "TCP", "port": 9090}]},
            {"from": [{"podSelector": {"matchLabels": {"role": "runtime"}}}]}
        ],
        "egress": [
            {"to": [{"ipBlock": {"cidr": "192.0.2.0/24", "except": ["192.0.2.0/25"]}}]}
        ]
    });
    serde_json::from_value(json!({
        "request": home_request,
        "receipt": {
            "volume_id": "home-fixture", "request_sha256": "b".repeat(64),
            "storage_reference": "home-sandbox", "storage_generation": "pvc-uid",
            "native_authority": {
                "sandbox_uid": "sandbox-uid", "pvc_uid": "pvc-uid",
                "claim": {
                    "name": "claim", "uid": "claim-uid", "resource_version": "7", "sandbox_name": "sandbox",
                    "request": {
                        "home": home_request, "runtime_generation": 3,
                        "pool": {
                            "spec": {
                                "image":{"uri":"registry.invalid/runtime:fixture","labels":{"runtime":"v3"}},
                                "generation":2,"cpu_millis":250,"memory_mib":512,"home":policy
                            },
                            "pod_policy":{
                                "service_account":"runtime","image_pull_secrets":["first","second"],
                                "template_network_policy":network,"runtime_class":"gvisor"
                            },
                            "name":"pool","uid":"pool-uid","template_name":"template",
                            "template_uid":"template-uid","config_sha256":"c".repeat(64)
                        }
                    }
                }
            }
        }
    }))
    .unwrap()
}

fn state_with_home(home: HomeVolumeAttachment) -> RuntimeState {
    RuntimeState {
        own_credential: false,
        home_directory: "/home/fixture".into(),
        provision: ProviderIdentity {
            sandbox_id: "sandbox-fixture".into(),
            generation: 3,
            image_sha256: "image".into(),
            spec_fingerprint: "spec".into(),
            runtime_contract: "contract".into(),
        },
        home_volume: Some(Box::new(home)),
    }
}

async fn require_rejects(
    adapter: &HostedAdapter,
    handle: &RuntimeHandle,
    retained: RuntimeState,
    expected: &RuntimeState,
) {
    assert_ne!(&retained, expected);
    adapter.states.lock().await.insert(handle.clone(), retained);
    assert_eq!(
        adapter.require_adopted_state(handle, expected).await,
        Err(AdapterError::Unavailable(
            "runtime adoption state was superseded".into()
        ))
    );
}

#[tokio::test]
async fn adopted_state_matches_full_retained_home() {
    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let adapter = adapter.hosted();
    let handle = RuntimeHandle::new("runtime-fixture");
    let home = home_fixture();
    let state = state_with_home(home.clone());
    assert!(!same_claim_fields(
        &adopted_home_fields::fields(None),
        &adopted_home_fields::fields(Some(&home)),
    ));

    assert!(matches!(
        adapter.require_adopted_state(&handle, &state).await,
        Err(AdapterError::Unavailable(_))
    ));
    adapter
        .states
        .lock()
        .await
        .insert(handle.clone(), state.clone());
    assert_eq!(adapter.require_adopted_state(&handle, &state).await, Ok(()));

    let mut missing_home = state.clone();
    missing_home.home_volume = None;
    require_rejects(adapter, &handle, missing_home, &state).await;
    let fields: [fn(&mut RuntimeState); 7] = [
        |state| state.own_credential = true,
        |state| state.home_directory.push_str("/moved"),
        |state| state.provision.sandbox_id.push_str("-other"),
        |state| state.provision.generation += 1,
        |state| state.provision.image_sha256.push_str("-different"),
        |state| state.provision.spec_fingerprint.push_str("-different"),
        |state| state.provision.runtime_contract.push_str("-different"),
    ];
    for change in fields {
        let mut changed = state.clone();
        change(&mut changed);
        require_rejects(adapter, &handle, changed, &state).await;
    }

    let expected_fields = adopted_home_fields::fields(Some(&home));
    let original = serde_json::to_value(&home).unwrap();
    let holder = "/receipt/native_authority/claim/request/pool";
    for (path, value) in [
        ("/request/scope".into(), Value::Null),
        ("/request/policy/capacity_gib".into(), json!(65)),
        (
            "/receipt/storage_generation".into(),
            json!("replacement-pvc"),
        ),
        ("/receipt/native_authority".into(), Value::Null),
        (
            "/receipt/native_authority/claim/resource_version".into(),
            json!("8"),
        ),
        (
            "/receipt/native_authority/claim/sandbox_name".into(),
            Value::Null,
        ),
        (format!("{holder}/spec/image/labels/runtime"), json!("v4")),
        (
            format!("{holder}/pod_policy/image_pull_secrets"),
            json!(["second", "first"]),
        ),
        (
            format!("{holder}/pod_policy/template_network_policy/ingress/0/ports/0/port"),
            json!(9091),
        ),
        (
            format!("{holder}/pod_policy/template_network_policy/egress/0/to/0/ipBlock/except/0"),
            json!("192.0.2.128/25"),
        ),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(&path).unwrap() = value;
        let changed: HomeVolumeAttachment = serde_json::from_value(changed).unwrap();
        assert_ne!(home, changed, "{path}");
        assert!(
            !same_claim_fields(
                &expected_fields,
                &adopted_home_fields::fields(Some(&changed))
            ),
            "{path}"
        );
        require_rejects(adapter, &handle, state_with_home(changed), &state).await;
    }

    let mut reordered = home.clone();
    let pod = &mut reordered
        .receipt
        .native_authority
        .as_mut()
        .unwrap()
        .claim
        .request
        .pool
        .pod_policy;
    let mut network = serde_json::to_value(pod.template_network_policy.as_ref().unwrap()).unwrap();
    network["ingress"].as_array_mut().unwrap().reverse();
    pod.template_network_policy =
        Some(NativeTemplateNetworkPolicy::parse(&network.to_string()).unwrap());
    assert_ne!(home, reordered);
    assert!(!same_claim_fields(
        &expected_fields,
        &adopted_home_fields::fields(Some(&reordered))
    ));
    require_rejects(adapter, &handle, state_with_home(reordered), &state).await;
}

#[tokio::test]
async fn adopted_state_refuses_each_same_home_with_a_different_mode() {
    use crate::HomeVolumeMode;

    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let adapter = adapter.hosted();
    let handle = RuntimeHandle::new("runtime-mode-fixture");
    let home = home_fixture();
    let expected = state_with_home(home.clone());
    adapter
        .states
        .lock()
        .await
        .insert(handle.clone(), expected.clone());
    assert_eq!(adapter.require_adopted_state(&handle, &expected).await, Ok(()));

    let mode_fields: [fn(&mut HomeVolumeAttachment) -> &mut HomeVolumeMode; 3] = [
        |home| &mut home.request.policy.mode,
        |home| {
            &mut home.receipt.native_authority.as_mut().unwrap().claim.request.home.policy.mode
        },
        |home| {
            &mut home.receipt.native_authority.as_mut().unwrap().claim.request.pool.spec.home.mode
        },
    ];
    for mode_field in mode_fields {
        for mode in [HomeVolumeMode::NativeVctFullHomeV2, HomeVolumeMode::LegacySnapshot] {
            let mut observed = home.clone();
            let observed_mode = mode_field(&mut observed);
            assert_eq!(*observed_mode, HomeVolumeMode::NativeVctEmptyV1);
            *observed_mode = mode;
            require_rejects(adapter, &handle, state_with_home(observed), &expected).await;
        }
    }
}
