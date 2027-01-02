use layer3_adapter::agent_sandbox::{
    retained_native_claim_fields, retained_native_claim_matches, retained_native_cleanup_matches,
    retained_native_cleanup_observation, retained_native_cleanup_views_match,
    retained_native_request_fields, retained_native_request_matches, same_claim_fields, ClaimField,
    NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup,
    NativePoolMember, NativePoolPodPolicy, NativePoolSpec, NativeTemplateNetworkPolicy,
};
use layer3_adapter::{HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest, RuntimeImage};
use serde_json::json;

#[test]
fn native_provider_identity_matches_exact_typed_records() {
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "fixture".into(),
        capacity_gib: 64,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let network = json!({
        "ingress": [{
            "from": [{"namespaceSelector": {"matchLabels": {"team": "a", "tier": "blue"}},
                "podSelector": {"matchExpressions": [{"key": "role", "operator": "In", "values": ["one", "two"]}]}}],
            "ports": [{"protocol": "TCP", "port": 9090, "endPort": 9091}]
        }, {}],
        "egress": [{"to": [{"ipBlock": {"cidr": "10.0.0.0/8", "except": ["10.1.0.0/16", "10.2.0.0/16"]}}]}]
    });
    let parse =
        |value: &serde_json::Value| NativeTemplateNetworkPolicy::parse(&value.to_string()).unwrap();
    let original = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                generation: 3,
                image: RuntimeImage {
                    uri: "fixture".into(),
                    labels: [("a".into(), "value".into()), ("b".into(), "value".into())].into(),
                },
                cpu_millis: 100,
                memory_mib: 1024,
                home: policy.clone(),
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: Some("runtime".into()),
                service_account: "fixture".into(),
                image_pull_secrets: vec!["one".into(), "two".into()],
                template_network_policy: Some(parse(&network)),
                fs_group_change_policy: None,
            },
            name: "pool".into(),
            uid: "pool-uid".into(),
            template_name: "template".into(),
            template_uid: "template-uid".into(),
            config_sha256: "digest".into(),
        },
        home: HomeVolumeRequest {
            volume_id: "volume".into(),
            sandbox_id: "sandbox".into(),
            policy,
            scope: None,
        },
        runtime_generation: 5,
    };
    let record = |request: &NativePoolClaimRequest| NativePoolClaim {
        request: request.clone(),
        name: "claim".into(),
        uid: "claim-uid".into(),
        resource_version: "123".into(),
        sandbox_name: Some("member-a".into()),
    };
    let claim = record(&original);
    let request_fields = retained_native_request_fields(&original);
    let claim_fields = retained_native_claim_fields(&claim);
    let (request_prefix, metadata) = claim_fields.split_at(request_fields.len());
    assert!(same_claim_fields(request_prefix, &request_fields));
    assert!(matches!(
        metadata,
        [
            ClaimField::Text("claim"),
            ClaimField::Text("claim-uid"),
            ClaimField::Text("123"),
            ClaimField::Present,
            ClaimField::Text("member-a"),
        ]
    ));
    let cleanup = NativePoolCleanup {
        request: original.clone(),
        claim: Some(claim.clone()),
        members: vec![
            NativePoolMember::new("member-a".into(), "pod-a".into(), Some("pvc-a".into())),
            NativePoolMember::new("member-b".into(), "pod-b".into(), None),
        ],
    };
    let check = |other: &NativePoolClaimRequest, expected: bool| {
        assert_eq!(&original == other, expected);
        assert_eq!(retained_native_request_matches(&original, other), expected);
        assert_eq!(retained_native_request_matches(other, &original), expected);
        assert_eq!(
            same_claim_fields(
                &retained_native_request_fields(&original),
                &retained_native_request_fields(other)
            ),
            expected
        );
        assert_eq!(
            retained_native_claim_matches(&claim, &record(other)),
            expected
        );
        assert_eq!(
            same_claim_fields(
                &retained_native_claim_fields(&claim),
                &retained_native_claim_fields(&record(other))
            ),
            expected
        );
        let mut changed = cleanup.clone();
        changed.request = other.clone();
        assert_eq!(
            retained_native_cleanup_matches(&cleanup, &changed),
            expected
        );
        let mut changed = cleanup.clone();
        changed.claim = Some(record(other));
        assert_eq!(
            retained_native_cleanup_matches(&cleanup, &changed),
            expected
        );
    };
    let restored: NativePoolClaimRequest =
        serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
    check(&restored, true);
    let mut changed = original.clone();
    changed
        .pool
        .spec
        .image
        .labels
        .insert("a".into(), "changed".into());
    check(&changed, false);
    changed.pool.spec.image.labels.remove("a");
    changed
        .pool
        .spec
        .image
        .labels
        .insert("c".into(), "value".into());
    check(&changed, false);
    changed.pool.spec.image.labels.remove("c");
    check(&changed, false);
    let mut reordered = original.clone();
    let label = reordered.pool.spec.image.labels.remove("a").unwrap();
    reordered.pool.spec.image.labels.insert("a".into(), label);
    check(&reordered, true);
    for (pointer, replacement) in [
        (
            "/ingress/0/from/0/namespaceSelector/matchLabels/tier",
            json!("red"),
        ),
        (
            "/ingress/0/from/0/podSelector/matchExpressions/0/key",
            json!("different"),
        ),
        (
            "/ingress/0/from/0/podSelector/matchExpressions/0/operator",
            json!("NotIn"),
        ),
        (
            "/ingress/0/from/0/podSelector/matchExpressions/0/values",
            json!(["two", "one"]),
        ),
        ("/ingress/0/ports/0/protocol", json!("UDP")),
        ("/ingress/0/ports/0/port", json!(9080)),
        ("/ingress/0/ports/0/endPort", json!(9092)),
        ("/egress/0/to/0/ipBlock/cidr", json!("10.0.0.0/9")),
        (
            "/egress/0/to/0/ipBlock/except",
            json!(["10.2.0.0/16", "10.1.0.0/16"]),
        ),
    ] {
        let mut value = network.clone();
        *value.pointer_mut(pointer).unwrap() = replacement;
        let mut changed = original.clone();
        changed.pool.pod_policy.template_network_policy = Some(parse(&value));
        check(&changed, false);
    }
    for (path, key) in [
        ("/ingress/0/from/0", "namespaceSelector"),
        ("/ingress/0/from/0/podSelector", "matchExpressions"),
        ("/ingress/0/ports/0", "protocol"),
        ("/egress/0/to/0/ipBlock", "except"),
    ] {
        let mut value = network.clone();
        value
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key);
        let mut changed = original.clone();
        changed.pool.pod_policy.template_network_policy = Some(parse(&value));
        check(&changed, false);
    }
    for (field, value) in [("from", json!([])), ("ports", json!([]))] {
        let mut policy = network.clone();
        policy["ingress"][1][field] = value;
        let mut changed = original.clone();
        changed.pool.pod_policy.template_network_policy = Some(parse(&policy));
        check(&changed, false);
    }
    let mut policy = network.clone();
    policy["ingress"].as_array_mut().unwrap().reverse();
    let mut changed = original.clone();
    changed.pool.pod_policy.template_network_policy = Some(parse(&policy));
    check(&changed, false);
    let mut policy = network.clone();
    policy["ingress"][0]["from"][0]["namespaceSelector"]["matchLabels"] =
        json!({"tier": "blue", "team": "a"});
    let mut changed = original.clone();
    changed.pool.pod_policy.template_network_policy = Some(parse(&policy));
    check(&changed, true);

    let mut changed = original.clone();
    changed.pool.pod_policy.template_network_policy = None;
    check(&changed, false);
    let mut changed = original.clone();
    changed.pool.pod_policy.image_pull_secrets.reverse();
    check(&changed, false);
    let mut changed = original.clone();
    changed.pool.spec.generation += 1;
    check(&changed, false);
    let mut changed = original.clone();
    changed.pool.spec.home.mode = HomeVolumeMode::NativeVctEmptyV1;
    check(&changed, false);
    let mut changed = original.clone();
    changed.home.policy.mode = HomeVolumeMode::NativeVctEmptyV1;
    check(&changed, false);
    let mut changed = original.clone();
    changed.pool.pod_policy.fs_group_change_policy =
        Some(layer3_adapter::agent_sandbox::NativeFsGroupChangePolicy::OnRootMismatch);
    check(&changed, false);
    let mut changed = original.clone();
    changed.runtime_generation += 1;
    check(&changed, false);
    let mut changed = original.clone();
    changed.home.policy.capacity_gib += 1;
    check(&changed, false);
    let changes = [
        NativePoolClaim {
            name: "other".into(),
            ..claim.clone()
        },
        NativePoolClaim {
            uid: "other".into(),
            ..claim.clone()
        },
        NativePoolClaim {
            resource_version: "124".into(),
            ..claim.clone()
        },
        NativePoolClaim {
            sandbox_name: None,
            ..claim.clone()
        },
    ];
    for changed in changes {
        assert!(!retained_native_claim_matches(&claim, &changed));
        let changed = NativePoolCleanup {
            claim: Some(changed),
            ..cleanup.clone()
        };
        assert!(!retained_native_cleanup_matches(&cleanup, &changed));
    }
    assert!(retained_native_cleanup_matches(&cleanup, &cleanup));
    let observed = retained_native_cleanup_observation(&cleanup);
    let request_fields: Vec<ClaimField<'_>> = retained_native_request_fields(&cleanup.request);
    assert!(same_claim_fields(&observed.request, &request_fields));
    assert!(std::ptr::eq(observed.members, cleanup.members.as_slice()));
    assert!(same_claim_fields(
        observed.recorded.as_deref().unwrap(),
        &retained_native_claim_fields(cleanup.claim.as_ref().unwrap()),
    ));
    assert!(retained_native_cleanup_views_match(
        observed.as_view(),
        observed.as_view()
    ));

    let mut changed = cleanup.clone();
    changed.claim = None;
    assert!(!retained_native_cleanup_matches(&cleanup, &changed));
    let mut changed = cleanup.clone();
    changed.members.reverse();
    assert!(!retained_native_cleanup_matches(&cleanup, &changed));
    let mut changed = cleanup.clone();
    changed.members[0].pvc_uid = None;
    assert!(!retained_native_cleanup_matches(&cleanup, &changed));
    let mut changed = cleanup.clone();
    changed.members[1].uid = "different".into();
    assert!(!retained_native_cleanup_matches(&cleanup, &changed));
    let mut changed = cleanup.clone();
    changed.members.pop();
    assert!(!retained_native_cleanup_matches(&cleanup, &changed));
}
