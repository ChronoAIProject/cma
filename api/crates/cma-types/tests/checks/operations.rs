use crate::{error, hash, labels, uuid4};
use cma_types::{operation::valid_idempotency_key, *};
use sha2::{Digest, Sha256};
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn visible_ascii_and_claims() {
    for len in [0, 1, 2, 254, 255, 256, 257, 4096] {
        assert_eq!(
            valid_idempotency_key(&vec![b'!'; len]),
            (1..=255).contains(&len)
        );
    }
    for byte in 0..=255 {
        for i in [0, 127, 254] {
            let mut key = [b'~'; 255];
            key[i] = byte;
            assert_eq!(valid_idempotency_key(&key), (33..=126).contains(&byte));
        }
    }
    for (name, key, at, ttl, fp) in [
        ("", "", UNIX_EPOCH, Duration::ZERO, [0; 32]),
        (
            "start",
            "attempt",
            UNIX_EPOCH + Duration::from_secs(34),
            Duration::from_secs(72),
            [9; 32],
        ),
        (
            "op",
            &" ".repeat(256),
            UNIX_EPOCH - Duration::from_secs(1),
            Duration::MAX,
            [255; 32],
        ),
    ] {
        let make = || OperationClaim::new(SubjectId::new("subject"), name, key, fp, at, ttl);
        let claim = make();
        assert_eq!(claim.clone(), claim);
        uuid4(claim.claim_id(), "");
        assert_ne!(claim.claim_id(), make().claim_id());
        assert_eq!(claim.subject(), &SubjectId::new("subject"));
        assert_eq!(claim.operation(), name);
        assert_eq!(claim.key(), key);
        assert_eq!(claim.fingerprint(), &fp);
        assert_eq!(claim.lease_expires_at(), at);
        assert_eq!(claim.outcome_retention(), ttl);
    }
    use OperationReservation::*;
    for (value, text) in [
        (Acquired, "Acquired"),
        (Pending, "Pending"),
        (RecoveryRequired, "RecoveryRequired"),
        (Complete(vec![]), "Complete([])"),
        (Complete(vec![0, 255]), "Complete([0, 255])"),
        (FingerprintMismatch, "FingerprintMismatch"),
    ] {
        assert_eq!(format!("{value:?}"), text);
        assert_eq!(value.clone(), value);
    }
}

#[test]
fn store_errors() {
    use StoreError::*;
    error(Unavailable("offline".into()), "store unavailable: offline");
    error(Malformed("x".into()), "stored data not usable: x");
    error(
        ReferenceUnavailable("".into()),
        "requested reference unavailable: ",
    );
    error(
        RevisionConflict {
            expected: 0,
            actual: u64::MAX,
        },
        "stored revision changed: expected 0, found 18446744073709551615",
    );
}

fn digest(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data))
}

// Construct one byte vector using the persisted eight-byte network length for each field.
fn framed(tag: &str, fields: &[&str]) -> String {
    let mut encoded = format!("cma:v2:{tag}:").into_bytes();
    for field in fields {
        encoded.extend_from_slice(&(field.len() as u64).to_be_bytes());
        encoded.extend_from_slice(field.as_bytes());
    }
    digest(encoded)
}

#[test]
fn ingress_and_shards() {
    assert_eq!(SHARD_BUCKET_COUNT, 1024);
    for (s, bucket) in [("", 0), ("123456789", 294), ("☃", 852), ("pool-alpha", 898)] {
        assert_eq!(pool_shard_id(s), bucket);
        assert_eq!(sandbox_shard_id(s), bucket);
    }
    let mut seen = [false; 1024];
    for i in 0..20000 {
        let name = format!("resource-{i}");
        let b = (crc32fast::hash(name.as_bytes()) & 1023) as u16;
        assert_eq!(pool_shard_id(&name), b);
        assert_eq!(sandbox_shard_id(&name), b);
        seen[b as usize] = true;
    }
    assert!(seen.into_iter().all(|x| x));
    for input in [
        &b""[..],
        b"abc",
        b"\0\xff",
        br#"{"enabled":true}"#,
        br#"{"enabled":false}"#,
        &[1; 4096],
    ] {
        assert_eq!(ingress_payload_digest(input), digest(input));
    }
    let key = DeterministicKeyTree::ingress_scope_key;
    for owner in ["", "user", "user:é"] {
        for route in ["", "start", "é:start"] {
            for client in ["", "example", "start:example", &"x".repeat(255)] {
                let expected = if owner == "user:é" || route == "é:start" {
                    framed("ing-framed", &[owner, route, client])
                } else {
                    digest(format!("cma:v2:ing:{owner}:{route}:{client}"))
                };
                assert_eq!(key(owner, route, client), expected);
            }
        }
    }
}

#[test]
fn durable_names_and_status() {
    use OutboxStatus::*;
    let statuses = [
        (GuardPending, "guard_pending"),
        (Pending, "pending"),
        (Settled, "settled"),
        (DeadLetter, "dead_letter"),
    ];
    labels(&statuses);
    for (s, name) in statuses {
        assert_eq!(s.as_str(), name);
        for (other, _) in statuses {
            assert_eq!(hash(s) == hash(other), s == other);
        }
    }
    crate::rejects::<OutboxStatus>(&[r#""GuardPending""#]);
    for id in ["", "sbx-a", "a:b", "☃"] {
        assert_eq!(
            DeterministicKeyTree::runtime_allocation_name(id),
            format!("sbx-{id}")
        );
        for scope in ["", "a", "a:b", "ab"] {
            for n in [0, 1, u64::MAX] {
                let name = DeterministicKeyTree::pool_claim_name(scope, id, n);
                assert_eq!(
                    name,
                    &framed("pool-claim", &[scope, id, &n.to_string()])[..48]
                );
            }
        }
    }
}

fn check_key(key: DerivedOpKey, expected: &str) {
    assert_eq!(key.as_str(), expected);
    assert_eq!(key.to_string(), expected);
    assert_eq!(hash(&key), hash(expected));
    assert_eq!(key.clone(), key);
    assert_eq!(format!("{key:?}"), format!("DerivedOpKey(\"{expected}\")"));
}

#[test]
fn generation_keys_and_debt_scope() {
    use CompensationDebtKind::*;
    let kinds = [
        (CredentialRevoke, "credential_revoke"),
        (ChannelUnbind, "channel_unbind"),
        (HomeStorageRelease, "home_storage_release"),
        (PoolClaimCleanup, "pool_claim_cleanup"),
    ];
    labels(&kinds);
    for (kind, label) in kinds {
        assert_eq!(kind.as_str(), label);
        for (other, _) in kinds {
            assert_eq!(hash(kind) == hash(other), kind == other);
        }
    }
    for resource in ["", "a", "a:b", "é"] {
        for op in ["", "b:c", "c"] {
            for fence in [0, 7, 8, u64::MAX] {
                let tree = DeterministicKeyTree::new(resource, op, fence);
                let retry = DeterministicKeyTree::new(resource, op, fence);
                assert_eq!(tree.clone(), retry);
                let generation = fence.to_string();
                let effect = |fields: &[&str]| {
                    framed("op", &[&[resource, op, &generation][..], fields].concat())
                };
                check_key(
                    tree.credential_issuance_key(),
                    &effect(&["credential", "mint"]),
                );
                check_key(
                    tree.pool_claim_lease_key(),
                    &effect(&["warm_pool", "claim_lease"]),
                );
                assert_eq!(tree.pool_claim_lease_key(), retry.pool_claim_lease_key());
                for (n, action) in [
                    (0, "default-workspace"),
                    (1, "profile-workspace-1"),
                    (u16::MAX, "profile-workspace-65535"),
                ] {
                    let expected = effect(&["supervisor", action]);
                    check_key(tree.supervisor_operation_key(action), &expected);
                    assert_eq!(
                        tree.bootstrap_workspace_id(n).0,
                        format!("wks_{}", &expected[..60])
                    );
                }
                for n in [0, 2, u64::MAX] {
                    let number = n.to_string();
                    let funding = effect(&["funding", "operation", &number]);
                    check_key(tree.funding_operation_key(n), &funding);
                    for slot in [0, 5, u64::MAX] {
                        check_key(
                            tree.funding_reservation_key(n, slot),
                            &framed(
                                "op",
                                &["funding", "reservation", &funding, &slot.to_string()],
                            ),
                        );
                    }
                    for (action, target) in [
                        ("", ""),
                        ("apply", "a:1"),
                        ("remove", "a:1"),
                        ("apply", "a:2"),
                    ] {
                        check_key(
                            tree.supervisor_operation_key(action),
                            &effect(&["supervisor", action]),
                        );
                        check_key(
                            tree.provider_mutation_key(action, target, n),
                            &effect(&["provider", action, target, &number]),
                        );
                        for (kind, label) in kinds {
                            check_key(
                                tree.compensation_effect_key(kind, action, target),
                                &effect(&["compensation", label, action, target]),
                            );
                            let debt = digest(format!("cma:v2:debt:{resource}:{label}:{fence}"));
                            assert_eq!(tree.compensation_debt_key(kind), debt);
                        }
                    }
                }
            }
        }
    }
}
