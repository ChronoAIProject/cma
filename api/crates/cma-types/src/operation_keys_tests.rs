use super::*;

#[test]
fn ingress_scope_is_stable_and_scoped_to_all_three_fields() {
    let key = DeterministicKeyTree::ingress_scope_key;
    let expected = "de9897008e98dae0fec62c144a381efb49c8fddc8a7d867ce0c35223e495e209";
    assert_eq!(key("owner-a", "create", "client:a"), expected);
    assert_ne!(key("owner-b", "create", "client:a"), expected);
    assert_ne!(key("owner-a", "update", "client:a"), expected);
    assert_ne!(key("owner-a", "create", "client:b"), expected);
}

#[test]
fn ingress_scope_preserves_boundaries_for_opaque_owners_and_routes() {
    let key = DeterministicKeyTree::ingress_scope_key;
    let owner_with_colon = key("owner:é", "create", "example");
    let route_with_colon = key("owner", "é:create", "example");
    let client_key_with_colon = key("owner", "é", "create:example");

    assert_eq!(
        owner_with_colon,
        "1337761c11343bb3abd10eb205b06c5d0a1cab9aa62202f72a82be880b9dae88"
    );
    assert_eq!(
        route_with_colon,
        "437e46705d29fa6064095d1d8e80e43784790842db214a22020140c0bbb0bb28"
    );
    assert_eq!(
        client_key_with_colon,
        "9a9741ce0e55408a1eb1172683ab2b50e6ad9a60a2553ff45ca37b99a0d616bc"
    );
    assert_ne!(owner_with_colon, route_with_colon);
    assert_ne!(owner_with_colon, client_key_with_colon);
    assert_ne!(route_with_colon, client_key_with_colon);
}

#[test]
fn effect_keys_are_stable_and_include_the_full_operation_identity() {
    let tree = DeterministicKeyTree::new("sandbox-a", "operation-a", 7);
    let credential_key = tree.credential_issuance_key();
    let supervisor_key = tree.supervisor_operation_key("open");
    assert_eq!(
        credential_key.as_str(),
        "e25340587c01612863e5c24a3e67d04ea65050f41123e29c0ffc98b0596a7058"
    );
    assert_eq!(
        supervisor_key.to_string(),
        "6d7d17718fba46828fa6d370f11819003c80c2270919b6913e576982029ab9eb"
    );
    assert_ne!(credential_key, tree.supervisor_operation_key("mint"));
    assert_ne!(supervisor_key, tree.supervisor_operation_key("close"));

    let recovered = DeterministicKeyTree::new("sandbox-a", "operation-a", 7);
    assert_eq!(credential_key, recovered.credential_issuance_key());
    assert_eq!(supervisor_key, recovered.supervisor_operation_key("open"));

    for changed in [
        DeterministicKeyTree::new("sandbox-b", "operation-a", 7),
        DeterministicKeyTree::new("sandbox-a", "operation-b", 7),
        DeterministicKeyTree::new("sandbox-a", "operation-a", 8),
    ] {
        assert_ne!(credential_key, changed.credential_issuance_key());
        assert_ne!(supervisor_key, changed.supervisor_operation_key("open"));
    }

    assert_ne!(
        DeterministicKeyTree::new("sandbox:a", "operation", 7).supervisor_operation_key("open"),
        DeterministicKeyTree::new("sandbox", "a:operation", 7).supervisor_operation_key("open")
    );
}

#[test]
fn bootstrap_workspace_ids_fit_the_receiver_and_preserve_effect_keys() {
    let tree = DeterministicKeyTree::new("sandbox-a", "operation-a", 7);
    for (index, action, full_key) in [
        (
            0,
            "default-workspace",
            "4a2b15dd2840c4f6d7d771b55799dec2e31c81be44b5ead79a3a6a2fea0fe101",
        ),
        (
            1,
            "profile-workspace-1",
            "3e7bbcfa8e90d0c43bfb9ac459cf2734c5b27b2223c407332cb01961a0f53f38",
        ),
        (
            u16::MAX,
            "profile-workspace-65535",
            "eb3919826ecc407b4ff9af13c59a9ea87979655d2fb77086456dfd666e5fcaed",
        ),
    ] {
        assert_eq!(tree.supervisor_operation_key(action).as_str(), full_key);
        let workspace_id = tree.bootstrap_workspace_id(index);
        assert_eq!(workspace_id.as_str(), format!("wks_{}", &full_key[..60]));
        assert_eq!(workspace_id.as_str().len(), 64);
    }
}

#[test]
fn funding_and_provider_keys_preserve_admitted_effect_identity() {
    let tree = DeterministicKeyTree::new("sandbox-a", "operation-a", 7);
    let operation = tree.funding_operation_key(2);
    let reservation = tree.funding_reservation_key(2, 5);
    let mutation = tree.provider_mutation_key("apply", "target:1", 3);
    assert_eq!(
        operation.as_str(),
        "db4893860ef2ed89e9544a3bb97a135f7863e11c14df973044e4c03709716c5c"
    );
    assert_eq!(
        reservation.as_str(),
        "d9d67826854e6a278c7b88bfa8b882df0326248795a2702cd4f0ca7f41e84b4c"
    );
    assert_eq!(
        mutation.as_str(),
        "1a0bbacc01ebd8eb3cf99df3fec09b52fb7f6198a0a1fe33a2540c5af714edf5"
    );

    let reclaimed = DeterministicKeyTree::new("sandbox-a", "operation-a", 7);
    assert_eq!(operation, reclaimed.funding_operation_key(2));
    assert_eq!(reservation, reclaimed.funding_reservation_key(2, 5));
    assert_eq!(
        mutation,
        reclaimed.provider_mutation_key("apply", "target:1", 3)
    );
    assert_ne!(operation, reservation);
    assert_ne!(operation, tree.funding_operation_key(3));
    assert_ne!(reservation, tree.funding_reservation_key(3, 5));
    assert_ne!(reservation, tree.funding_reservation_key(2, 6));
    assert_ne!(
        mutation,
        tree.provider_mutation_key("remove", "target:1", 3)
    );
    assert_ne!(mutation, tree.provider_mutation_key("apply", "target:2", 3));
    assert_ne!(mutation, tree.provider_mutation_key("apply", "target:1", 4));
    assert_ne!(mutation, tree.supervisor_operation_key("apply"));

    let next_operation = DeterministicKeyTree::new("sandbox-a", "operation-a", 8);
    assert_ne!(operation, next_operation.funding_operation_key(2));
    assert_ne!(reservation, next_operation.funding_reservation_key(2, 5));
    assert_ne!(
        mutation,
        next_operation.provider_mutation_key("apply", "target:1", 3)
    );
}

#[test]
fn compensation_effect_key_is_stable_across_reclaim_and_distinct_per_target() {
    use CompensationDebtKind::{ChannelUnbind, CredentialRevoke};

    let first_claim = DeterministicKeyTree::new("sandbox-a", "operation-a", 7);
    let later_claim = DeterministicKeyTree::new("sandbox-a", "operation-a", 7);
    let effect = first_claim.compensation_effect_key(ChannelUnbind, "unbind", "channel-a:1");

    assert_eq!(
        effect.as_str(),
        "5221c23df8cf3c513ff7815a1f69328192258541d25aecd26a05d681ecd38706"
    );
    assert_eq!(
        effect,
        later_claim.compensation_effect_key(ChannelUnbind, "unbind", "channel-a:1")
    );
    assert_ne!(
        effect.as_str(),
        first_claim.compensation_debt_key(ChannelUnbind)
    );
    for (kind, action, target) in [
        (ChannelUnbind, "unbind", "channel-a:2"),
        (ChannelUnbind, "unbind", "channel-b:1"),
        (ChannelUnbind, "inspect", "channel-a:1"),
        (CredentialRevoke, "unbind", "channel-a:1"),
    ] {
        assert_ne!(
            effect,
            first_claim.compensation_effect_key(kind, action, target)
        );
    }
    assert_ne!(
        effect,
        DeterministicKeyTree::new("sandbox-a", "operation-a", 8).compensation_effect_key(
            ChannelUnbind,
            "unbind",
            "channel-a:1"
        )
    );
}

#[test]
fn allocation_name_follows_the_sandbox() {
    assert_eq!(
        DeterministicKeyTree::runtime_allocation_name("sandbox-a"),
        "sbx-sandbox-a"
    );
    assert_eq!(
        DeterministicKeyTree::runtime_allocation_name("sandbox-b"),
        "sbx-sandbox-b"
    );
}

#[test]
fn compensation_debt_keys_match_the_migration_contract() {
    let tree = DeterministicKeyTree::new("sandbox-a", "operation-a", 7);
    let recovered = DeterministicKeyTree::new("sandbox-a", "operation-b", 7);
    for (kind, name, expected) in [
        (
            CompensationDebtKind::CredentialRevoke,
            "credential_revoke",
            "8e9fbd979a2f10250241ac1a4abe7eea1bd1b802537de361d7a4a3c4d157fac0",
        ),
        (
            CompensationDebtKind::ChannelUnbind,
            "channel_unbind",
            "cbb4e814cfdead5b4c4d0339f7fe8fab9e6651e0d346a3c2c9d3dd8320e54550",
        ),
        (
            CompensationDebtKind::HomeStorageRelease,
            "home_storage_release",
            "349bcb0677c87a5d366cb5f4911e73bbae46c5ba0afd39ca2ccccc84b40579ff",
        ),
        (
            CompensationDebtKind::PoolClaimCleanup,
            "pool_claim_cleanup",
            "c7dc5c07898e8e41fb7e3ad7916e037b0ee64eb40c3cf7261be408a6e9c9ebb5",
        ),
    ] {
        assert_eq!(kind.as_str(), name);
        let wire = serde_json::to_string(&kind).unwrap();
        assert_eq!(wire, format!("\"{name}\""));
        assert_eq!(
            serde_json::from_str::<CompensationDebtKind>(&wire).unwrap(),
            kind
        );

        assert_eq!(tree.compensation_debt_key(kind), expected);
        assert_eq!(recovered.compensation_debt_key(kind), expected);
        for changed in [
            DeterministicKeyTree::new("sandbox-b", "operation-a", 7),
            DeterministicKeyTree::new("sandbox-a", "operation-a", 8),
        ] {
            assert_ne!(changed.compensation_debt_key(kind), expected);
        }
    }
    assert!(serde_json::from_str::<CompensationDebtKind>(r#""unknown""#).is_err());
}

#[test]
fn outbox_statuses_have_stable_wire_and_label_values() {
    for (status, name) in [
        (OutboxStatus::GuardPending, "guard_pending"),
        (OutboxStatus::Pending, "pending"),
        (OutboxStatus::Settled, "settled"),
        (OutboxStatus::DeadLetter, "dead_letter"),
    ] {
        assert_eq!(status.as_str(), name);
        let wire = serde_json::to_string(&status).unwrap();
        assert_eq!(wire, format!("\"{name}\""));
        assert_eq!(serde_json::from_str::<OutboxStatus>(&wire).unwrap(), status);
    }
    assert!(serde_json::from_str::<OutboxStatus>(r#""GuardPending""#).is_err());
}

#[test]
fn ingress_digest_compares_canonical_payload_bytes() {
    let payload = br#"{"enabled":true}"#;
    let digest = ingress_payload_digest(payload);
    assert_eq!(
        digest,
        "26b3426b2593763c96d0890b4a77a0bbf66d13fc512b0c6b138a23c290f30a2a"
    );
    assert_eq!(ingress_payload_digest(payload), digest);
    assert_ne!(ingress_payload_digest(br#"{"enabled":false}"#), digest);
    assert_eq!(
        ingress_payload_digest(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn shard_buckets_match_ieee_crc32_of_utf8_bytes() {
    assert_eq!(SHARD_BUCKET_COUNT, 1024);
    for (id, bucket) in [
        ("", 0),
        ("123456789", 294),
        ("sandbox-a", 222),
        ("sandbox-b", 356),
        ("☃", 852),
        ("agent", 157),
        ("machine", 900),
        ("pool-alpha", 898),
    ] {
        assert_eq!(sandbox_shard_id(id), bucket, "{id:?}");
        assert_eq!(pool_shard_id(id), bucket, "{id:?}");
    }
}

#[test]
fn pool_claim_lease_and_name_are_deterministic_and_framed() {
    let tree = DeterministicKeyTree::new("sandbox-a", "operation-a", 7);
    let lease_key = tree.pool_claim_lease_key();
    assert_eq!(
        lease_key.as_str(),
        "9e8aadf9aaa57d2288329b141f1581c831bc6602416a35e689cb0ae1d03f0d2d"
    );
    assert_eq!(
        lease_key,
        DeterministicKeyTree::new("sandbox-a", "operation-a", 7).pool_claim_lease_key()
    );
    assert_ne!(lease_key, tree.credential_issuance_key());
    assert_ne!(
        lease_key.as_str(),
        tree.compensation_debt_key(CompensationDebtKind::PoolClaimCleanup)
    );
    for changed in [
        DeterministicKeyTree::new("sandbox-b", "operation-a", 7),
        DeterministicKeyTree::new("sandbox-a", "operation-b", 7),
        DeterministicKeyTree::new("sandbox-a", "operation-a", 8),
    ] {
        assert_ne!(lease_key, changed.pool_claim_lease_key());
    }

    let claim_name = DeterministicKeyTree::pool_claim_name("staging", "sandbox-a", 3);
    assert_eq!(claim_name.len(), 48);
    assert!(claim_name
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    assert_eq!(
        claim_name,
        "93f2ec69ec0a81d30ba2e319c30b82f2757efe77ab29c5ea"
    );
    assert_eq!(
        claim_name,
        DeterministicKeyTree::pool_claim_name("staging", "sandbox-a", 3)
    );
    assert_ne!(
        claim_name,
        DeterministicKeyTree::pool_claim_name("prod", "sandbox-a", 3)
    );
    assert_ne!(
        claim_name,
        DeterministicKeyTree::pool_claim_name("staging", "sandbox-b", 3)
    );
    assert_ne!(
        claim_name,
        DeterministicKeyTree::pool_claim_name("staging", "sandbox-a", 4)
    );
    // Framed boundaries prevent concatenation ambiguity across deployment and sandbox_id.
    assert_ne!(
        DeterministicKeyTree::pool_claim_name("a:b", "c", 1),
        DeterministicKeyTree::pool_claim_name("a", "b:c", 1)
    );
    assert_ne!(
        DeterministicKeyTree::pool_claim_name("ab", "c", 1),
        DeterministicKeyTree::pool_claim_name("a", "bc", 1)
    );
}
