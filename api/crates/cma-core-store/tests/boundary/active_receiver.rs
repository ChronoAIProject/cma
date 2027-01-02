use cma_core_store::work_schema::active_receiver::rules::*;
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn receiver_rules_qualify_members_epochs_and_grants() {
    for (stored, current) in [
        (Some(7), true),
        (Some(6), false),
        (Some(8), false),
        (Some(-7), false),
        (Some(65_543), false),
        (None, false),
    ] {
        assert_eq!(row_shard_is_current(stored, 7), current, "{stored:?}");
    }

    for (stored, observed) in [
        (StoredEpoch::Absent, ObservedEpoch::Known(0)),
        (StoredEpoch::Integer(0), ObservedEpoch::Known(0)),
        (
            StoredEpoch::Integer(i64::MAX),
            ObservedEpoch::Known(i64::MAX as u64),
        ),
        (StoredEpoch::Integer(-1), ObservedEpoch::Negative),
        (StoredEpoch::Integer(i64::MIN), ObservedEpoch::Negative),
        (StoredEpoch::Malformed, ObservedEpoch::Malformed),
    ] {
        assert_eq!(observed_epoch(stored), observed);
    }

    let started = ReceiverRuntime {
        runtime: "runtime",
        generation: Some(4),
        boot: Some("boot"),
    };
    let evidence = ReceiverEvidence {
        status: SandboxStatus::Active,
        protocol: 2,
        current_protocol: 2,
        member: "member",
        shard_is_owned: true,
        runtime: Some(started),
    };
    assert_eq!(receiver_generation(evidence), Some(4));
    for refused in [
        ReceiverEvidence {
            status: SandboxStatus::Paused,
            ..evidence
        },
        ReceiverEvidence {
            protocol: 1,
            ..evidence
        },
        ReceiverEvidence {
            member: "",
            ..evidence
        },
        ReceiverEvidence {
            shard_is_owned: false,
            ..evidence
        },
        ReceiverEvidence {
            runtime: None,
            ..evidence
        },
        ReceiverEvidence {
            runtime: Some(ReceiverRuntime {
                runtime: "",
                ..started
            }),
            ..evidence
        },
        ReceiverEvidence {
            runtime: Some(ReceiverRuntime {
                generation: None,
                ..started
            }),
            ..evidence
        },
        ReceiverEvidence {
            runtime: Some(ReceiverRuntime {
                generation: Some(0),
                ..started
            }),
            ..evidence
        },
        ReceiverEvidence {
            runtime: Some(ReceiverRuntime {
                boot: None,
                ..started
            }),
            ..evidence
        },
        ReceiverEvidence {
            runtime: Some(ReceiverRuntime {
                boot: Some(""),
                ..started
            }),
            ..evidence
        },
    ] {
        assert_eq!(receiver_generation(refused), None, "{refused:?}");
    }

    assert_eq!(receiver_fence(Some(9), 1), 9);
    assert_eq!(receiver_fence(Some(0), 1), 0);
    assert_eq!(receiver_fence(None, 1), 1);
    assert!(requires_due_delivery(
        ActiveReceiverPurpose::CredentialDelivery
    ));
    assert!(!requires_due_delivery(ActiveReceiverPurpose::Workspace));

    for (left, fresh) in [(1_501, true), (1_500, false), (0, false), (-1, false)] {
        assert_eq!(
            grant_is_fresh(10_000 + left, 10_000, 3_000),
            fresh,
            "{left}"
        );
    }
    assert!(!grant_is_fresh(i64::MIN, i64::MAX, 3_000));
    assert_eq!(next_receiver_epoch(0), Some(1));
    assert_eq!(next_receiver_epoch(u64::MAX), None);
}

#[test]
fn a_receiver_snapshot_binds_the_unchanged_active_sandbox() {
    use cma_core_store::work_schema::active_receiver::{
        active_receiver_snapshot, ReceiverSettings,
    };
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::{RuntimeBinding, SandboxStatus};
    use layer2_core::sandbox_shard_id;
    use mongodb::bson::{doc, Document};
    use std::time::Duration;

    let mut sandbox = super::retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: Some("boot".into()),
        runtime_id: "runtime".into(),
        runtime_version: "1".into(),
        provision_generation: Some(4),
        bound_at: sandbox.updated_at.clone(),
    });
    let settings = ReceiverSettings {
        rotation_age: Duration::from_secs(60),
        expiry_margin: Duration::from_secs(5),
        unnumbered_fence: 1,
        exclude_quarantined: |mut filter: Document| {
            filter.insert("quarantine", doc! { "$exists": false });
            filter
        },
        read_sandbox: |_| unreachable!("a snapshot filter reads no row"),
    };
    let shard = sandbox_shard_id(sandbox.id.as_str());
    let buckets = [shard];
    let scope = |member| WorkScope {
        member_instance_id: member,
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 3,
    };
    let conditions = |filter: &Document| {
        filter
            .get_document("$expr")
            .unwrap()
            .get_array("$and")
            .unwrap()
            .clone()
    };

    let (workspace, generation, fence) = active_receiver_snapshot(
        &scope("member"),
        &sandbox,
        ActiveReceiverPurpose::Workspace,
        &settings,
    )
    .unwrap()
    .unwrap();
    assert_eq!((generation, fence), (4, 1));
    assert_eq!(workspace.get_str("_id").unwrap(), sandbox.id.as_str());
    assert_eq!(workspace.get_str("owner").unwrap(), sandbox.owner.as_str());
    assert_eq!(workspace.get_str("status").unwrap(), "active");
    assert_eq!(workspace.get_i32("shard_id").unwrap(), i32::from(shard));
    assert!(workspace.contains_key("quarantine"));
    let matched = conditions(&workspace);
    assert_eq!(matched.len(), 5);
    assert_eq!(
        matched[0].as_document(),
        Some(&doc! { "$in": [{ "$type": "$op_lease" }, ["missing", "null"]] })
    );
    assert_eq!(matched[4].as_document(), Some(&doc! { "$literal": true }));

    let (delivery, ..) = active_receiver_snapshot(
        &scope("member"),
        &sandbox,
        ActiveReceiverPurpose::CredentialDelivery,
        &settings,
    )
    .unwrap()
    .unwrap();
    let bound = conditions(&delivery);
    assert_eq!(bound[..4], matched[..4]);
    let revision = i64::try_from(sandbox.revision).unwrap();
    let due = bound[4].as_document().unwrap().get_array("$and").unwrap();
    assert_eq!(
        due[0].as_document(),
        Some(&doc! { "$eq": ["$revision", revision] })
    );
    let ages = format!("{:?}", due[1]);
    assert!(ages.contains("60000") && ages.contains("5000"), "{ages}");

    for refused in ["", "member"] {
        let mut changed = sandbox.clone();
        if refused == "member" {
            changed.runtime.as_mut().unwrap().boot_id = None;
        }
        assert!(active_receiver_snapshot(
            &scope(refused),
            &changed,
            ActiveReceiverPurpose::Workspace,
            &settings
        )
        .unwrap()
        .is_none());
    }
}

#[test]
fn takeover_and_due_delivery_keep_their_exact_documents() {
    use cma_core_store::work_schema::active_receiver::{
        credential_delivery_due, renewal_due, renewal_due_at, replaceable_receiver,
    };
    use mongodb::bson::{doc, Bson};
    use std::time::Duration;

    let integer = |path: &str| doc! {"$in": [{"$type": path}, ["int", "long"]]};
    assert_eq!(
        replaceable_receiver(),
        doc! {"$or": [
            {"$in": [{"$type": "$active_credential_receiver"}, ["missing", "null"]]},
            {"$and": [
                {"$eq": [{"$type": "$active_credential_receiver"}, "object"]},
                {"$eq": [{"$type": "$active_credential_receiver.member"}, "string"]},
                integer("$active_credential_receiver.epoch"),
                integer("$active_credential_receiver.expires_at_ms"),
                {"$or": [
                    {"$lte": ["$active_credential_receiver.expires_at_ms", {"$toLong": "$$NOW"}]},
                    {"$ne": ["$active_credential_receiver.runtime", "$record.runtime"]},
                ]},
            ]},
        ]}
    );
    let time = |path: &str| doc! {"$convert": {"input": path, "to": "date", "onError": "$$NOW", "onNull": "$$NOW"}};
    assert_eq!(
        credential_delivery_due(Duration::from_secs(5), Duration::from_secs(2)),
        Ok(doc! {"$and": [
            {"$or": [
                {"$eq": [{"$type": "$record.credential.pending"}, "object"]},
                {"$and": [
                    {"$in": [{"$ifNull": ["$record.credential.source.kind", "managed"]}, ["managed", "managed_connection"]]},
                    {"$or": [
                        {"$gt": [{"$size": {"$ifNull": ["$record.credential.revoke_debt", []]}}, 0_i64]},
                        {"$lte": [time("$record.credential.current.issued_at"), {"$subtract": ["$$NOW", 5_000_i64]}]},
                        {"$lte": [time("$record.credential.current.expires_at"), {"$add": ["$$NOW", 2_000_i64]}]},
                        {"$gte": [
                            {"$ifNull": ["$record.credential.service_scope.credential_generation_floor", {"$ifNull": [{"$arrayElemAt": ["$record.credential.service_grants.credential_generation_floor", -1_i64]}, 0_i64]}]},
                            {"$ifNull": ["$record.credential.current.generation", 1_i64]},
                        ]},
                    ]},
                ]},
            ]},
            renewal_due(),
            {"$lte": [
                {"$ifNull": ["$credential_maintenance.lease_until_ms", 0_i64]},
                {"$toLong": "$$NOW"},
            ]},
        ]})
    );
    let hold = |now: Bson| {
        doc! {"$or": [
            {"$lte": [{"$ifNull": ["$credential_renewal.retry_at_ms", 0_i64]}, now]},
            {"$ne": ["$credential_renewal.key_generation", "$record.credential.key_generation"]},
            {"$ne": ["$credential_renewal.scope_floor", {"$ifNull": [
                "$record.credential.service_scope.credential_generation_floor",
                {"$ifNull": [{"$arrayElemAt": ["$record.credential.service_grants.credential_generation_floor", -1_i64]}, 0_i64]},
            ]}]},
        ]}
    };
    assert_eq!(renewal_due(), hold(doc! {"$toLong": "$$NOW"}.into()));
    assert_eq!(renewal_due_at(Bson::Int64(7)), hold(Bson::Int64(7)));
    assert!(credential_delivery_due(Duration::MAX, Duration::ZERO).is_err());
}

#[tokio::test]
async fn due_operations_require_a_readable_terminated_owner_roster() {
    use cma_core_store::CoreStore;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
    use mongodb::bson::{doc, Bson};
    use std::future;

    let (client, server) = super::played_server::start().await;
    let store = CoreStore::new(client.database(super::played_server::DATABASE));
    let scope = WorkScope {
        member_instance_id: "current-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[7],
        placement_revision: 11,
    };
    let never = || {
        future::poll_fn::<Result<Vec<String>, SandboxStoreError>, _>(|_| {
            panic!("the owner read must not run on an invalid or empty page")
        })
    };
    for limit in [0, MAX_PAGE_SIZE + 1] {
        assert_eq!(
            store
                .due_sandbox_operations(&scope, 17, None, limit, never())
                .await
                .err(),
            Some(SandboxStoreError::InvalidPage)
        );
    }
    let empty_scope = WorkScope {
        buckets: &[],
        ..scope
    };
    assert!(store
        .due_sandbox_operations(&empty_scope, 17, None, 1, never())
        .await
        .unwrap()
        .candidates
        .is_empty());
    assert!(super::played_server::take(&server).is_empty());
    for error in [
        SandboxStoreError::Corrupt("invalid terminated-owner row".into()),
        SandboxStoreError::Unavailable("terminated-owner read failed".into()),
    ] {
        assert_eq!(
            store
                .due_sandbox_operations(&scope, 17, None, 1, future::ready(Err(error.clone())))
                .await
                .err(),
            Some(error)
        );
        assert!(super::played_server::take(&server).is_empty());
    }
    for dead in [
        Vec::<String>::new(),
        vec![
            "terminated-a".into(),
            "terminated-b".into(),
            "terminated-a".into(),
        ],
    ] {
        assert!(store
            .due_sandbox_operations(&scope, 17, None, 1, future::ready(Ok(dead.clone())))
            .await
            .unwrap()
            .candidates
            .is_empty());
        let commands = super::played_server::take(&server);
        assert_eq!(commands.len(), 1);
        let command = &commands[0];
        assert_eq!(command.get_str("find").unwrap(), "sandboxes");
        let filter = command.get_document("filter").unwrap();
        let predicates = filter.get_array("$and").unwrap();
        let ownership = predicates[4]
            .as_document()
            .unwrap()
            .get_array("$or")
            .unwrap();
        let mut expected = vec![
            Bson::Document(doc! {"op_lease.owner_member": "current-member"}),
            Bson::Document(doc! {"op_lease.owner_member": "unclaimed"}),
            Bson::Document(doc! {"op_lease.lease_until_ms": {"$lte": 17_i64}}),
        ];
        if !dead.is_empty() {
            expected.push(Bson::Document(
                doc! {"op_lease.owner_member": {"$in": dead}},
            ));
        }
        assert_eq!(ownership, &expected);
    }
}
