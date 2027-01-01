use cma_core_store::sandbox_transactions::retirement_seal::rules::{
    retirement_aggregate_revision, retirement_debt_matches, retirement_finality_step,
    retirement_origin_fence, retirement_origin_matches, retirement_publication_source,
    retirement_publication_write, retirement_seal_lineage, retirement_seal_slot,
    retirement_signed_revision, retirement_supplement_key, InvalidRetirementFence,
    RetirementDebtIdentity, RetirementFinality, RetirementFinalityStep,
    RetirementPublicationSource, RetirementPublicationWrite, RetirementSealIdentity,
    StoredRetirementFence,
};
use cma_core_store::sandbox_transactions::{
    retirement_seal::{decode_retirement_origin_fence, RetirementOutcome, RetirementReceipt},
    ApplyError,
};
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};
use cma_types::operation_keys::CompensationDebtKind;
use layer2_core::{sandbox::store::SandboxStoreError, SandboxId, SubjectId};
use mongodb::bson::{doc, Bson};

#[test]
fn only_an_absent_origin_uses_the_current_fence() {
    assert_eq!(
        retirement_origin_fence(StoredRetirementFence::Absent, 8),
        Ok(8)
    );
    assert_eq!(
        decode_retirement_origin_fence(&doc! { "op_lease": {} }, 8).unwrap(),
        8
    );
    assert_eq!(
        decode_retirement_origin_fence(&doc! { "op_lease": { "admitted_fence": 0_i32 } }, 8)
            .unwrap(),
        0
    );
    assert_eq!(
        decode_retirement_origin_fence(&doc! { "op_lease": { "admitted_fence": 3_i64 } }, 8)
            .unwrap(),
        3
    );
    for field in [Bson::Null, Bson::Double(3.0), Bson::String("3".into())] {
        assert!(matches!(
            decode_retirement_origin_fence(&doc! { "op_lease": { "admitted_fence": field } }, 8),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                if message == "retirement admission fence is invalid"
        ));
    }
    assert!(matches!(
        decode_retirement_origin_fence(&doc! { "op_lease": { "admitted_fence": -1_i32 } }, 8),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
            if message == u64::try_from(-1_i32).unwrap_err().to_string()
    ));
    assert!(matches!(
        decode_retirement_origin_fence(&doc! {}, 8),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(
        retirement_origin_fence(StoredRetirementFence::Integer(0), 8),
        Ok(0)
    );
    assert_eq!(
        retirement_origin_fence(StoredRetirementFence::Integer(i64::MAX), 8),
        Ok(i64::MAX as u64)
    );
    assert_eq!(
        retirement_origin_fence(StoredRetirementFence::Integer(i64::MIN), 8),
        Err(InvalidRetirementFence::Negative(i64::MIN))
    );
    assert_eq!(
        retirement_origin_fence(StoredRetirementFence::Other, 8),
        Err(InvalidRetirementFence::Other)
    );
}

#[test]
fn seal_needs_its_parent_and_owner_slot() {
    let current = RetirementSealIdentity {
        sandbox: "sbx_1",
        owner: "owner",
        operation: "retire_1",
        fence: 7,
    };
    let kind = MajorOpKind::RetireSandbox;
    assert!(retirement_seal_lineage(current, current, kind));
    assert!(retirement_seal_lineage(
        RetirementSealIdentity {
            fence: 6,
            ..current
        },
        current,
        kind,
    ));
    for bad in [
        RetirementSealIdentity {
            fence: 0,
            ..current
        },
        RetirementSealIdentity {
            fence: 8,
            ..current
        },
        RetirementSealIdentity {
            sandbox: "sbx_2",
            ..current
        },
        RetirementSealIdentity {
            operation: "retire_2",
            ..current
        },
        RetirementSealIdentity {
            owner: "another",
            ..current
        },
    ] {
        assert!(!retirement_seal_lineage(bad, current, kind));
    }
    assert!(!retirement_seal_lineage(
        current,
        current,
        MajorOpKind::PauseSandbox
    ));
    assert!(retirement_seal_slot(6, 6, Some(true)));
    assert!(!retirement_seal_slot(6, 7, Some(true)));
    assert!(!retirement_seal_slot(6, 6, Some(false)));
    assert!(!retirement_seal_slot(6, 6, None));
}

#[test]
fn publication_only_accepts_the_current_retirement() {
    let lease = ActiveOpLease::successor(
        None,
        "retire".into(),
        MajorOpKind::RetireSandbox,
        "owner".into(),
        1000,
    )
    .unwrap();
    let other_kind = ActiveOpLease::successor(
        None,
        "retire".into(),
        MajorOpKind::PauseSandbox,
        "owner".into(),
        1000,
    )
    .unwrap();
    let resolve = |fence, lease, status, expected| {
        retirement_publication_source(fence, lease, status, expected)
    };
    assert!(matches!(
        resolve(FenceCheck::Current, Some(&lease), SandboxStatus::Retiring, "retire"),
        RetirementPublicationSource::Retiring(found) if std::ptr::eq(found, &lease)
    ));
    assert!(matches!(
        resolve(FenceCheck::Current, Some(&lease), SandboxStatus::Retired, "retire"),
        RetirementPublicationSource::Retired(found) if std::ptr::eq(found, &lease)
    ));
    assert!(matches!(
        resolve(
            FenceCheck::StaleFence,
            None,
            SandboxStatus::Active,
            "retire"
        ),
        RetirementPublicationSource::StaleFence
    ));
    for (fence, custody, status, operation) in [
        (FenceCheck::Current, None, SandboxStatus::Retiring, "retire"),
        (
            FenceCheck::Current,
            Some(&lease),
            SandboxStatus::Retiring,
            "other",
        ),
        (
            FenceCheck::Current,
            Some(&lease),
            SandboxStatus::Active,
            "retire",
        ),
        (
            FenceCheck::Superseded,
            Some(&lease),
            SandboxStatus::Retiring,
            "retire",
        ),
        (
            FenceCheck::Current,
            Some(&other_kind),
            SandboxStatus::Retiring,
            "retire",
        ),
    ] {
        assert!(matches!(
            resolve(fence, custody, status, operation),
            RetirementPublicationSource::Superseded
        ));
    }
}

#[test]
fn retirement_revision_increases_without_wrapping() {
    assert_eq!(retirement_aggregate_revision(0), Some(1));
    assert_eq!(retirement_aggregate_revision(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(retirement_aggregate_revision(u64::MAX), None);
    assert_eq!(retirement_signed_revision(i64::MIN), Some(i64::MIN + 1));
    assert_eq!(retirement_signed_revision(-1), Some(0));
    assert_eq!(retirement_signed_revision(i64::MAX - 1), Some(i64::MAX));
    assert_eq!(retirement_signed_revision(i64::MAX), None);
}

#[test]
fn a_retirement_receipt_keeps_its_stored_fields_and_original_outcome_payload() {
    let receipt = RetirementReceipt {
        sandbox_id: SandboxId("sbx_1".into()),
        owner: SubjectId::new("owner"),
        op_id: "retire".into(),
        op_fence: 8,
        accepted_at_ms: 12_345,
    };
    let stored = doc! {
        "sandbox_id": "sbx_1",
        "owner": "owner",
        "op_id": "retire",
        "op_fence": 8_i64,
        "accepted_at_ms": 12_345_i64,
    };
    assert_eq!(
        mongodb::bson::serialize_to_document(&receipt).unwrap(),
        stored
    );
    assert_eq!(
        mongodb::bson::deserialize_from_document::<RetirementReceipt>(stored.clone()).unwrap(),
        receipt,
    );
    let mut extra = stored;
    extra.insert("extra", Bson::Null);
    assert!(mongodb::bson::deserialize_from_document::<RetirementReceipt>(extra).is_err());
    for outcome in [
        RetirementOutcome::Sealed(receipt.clone()),
        RetirementOutcome::Replayed(receipt.clone()),
        RetirementOutcome::Retired {
            receipt: receipt.clone(),
            purge_after: "deadline".into(),
        },
    ] {
        assert_eq!(outcome.receipt(), &receipt);
    }
}

#[test]
fn only_an_applied_write_records_the_event() {
    for (observed, step) in [
        (
            TransitionOutcome::Applied,
            RetirementPublicationWrite::RecordEvent,
        ),
        (
            TransitionOutcome::StaleFence,
            RetirementPublicationWrite::StaleFence,
        ),
        (
            TransitionOutcome::Superseded,
            RetirementPublicationWrite::Superseded,
        ),
    ] {
        assert_eq!(retirement_publication_write(observed), step);
    }
}

#[test]
fn retirement_debts_use_the_exact_key_kind_and_origin() {
    let home = RetirementDebtIdentity {
        key: "home",
        kind: CompensationDebtKind::HomeStorageRelease,
        fence: Some(8),
    };
    assert!(retirement_debt_matches(home, home));
    for bad in [
        RetirementDebtIdentity {
            key: "other",
            ..home
        },
        RetirementDebtIdentity {
            kind: CompensationDebtKind::CredentialRevoke,
            ..home
        },
        RetirementDebtIdentity {
            fence: None,
            ..home
        },
        RetirementDebtIdentity {
            fence: Some(9),
            ..home
        },
    ] {
        assert!(!retirement_debt_matches(home, bad));
    }
    let origin = RetirementSealIdentity {
        sandbox: "sbx",
        owner: "owner",
        operation: "op",
        fence: 8,
    };
    assert!(retirement_origin_matches(origin, origin));
    for bad in [
        RetirementSealIdentity {
            sandbox: "other",
            ..origin
        },
        RetirementSealIdentity {
            owner: "other",
            ..origin
        },
        RetirementSealIdentity {
            operation: "other",
            ..origin
        },
        RetirementSealIdentity { fence: 9, ..origin },
    ] {
        assert!(!retirement_origin_matches(origin, bad));
    }
    assert!(retirement_supplement_key(Some("debt"), "debt"));
    assert!(!retirement_supplement_key(Some("other"), "debt"));
    assert!(!retirement_supplement_key(None, "debt"));
}

#[test]
fn retirement_targets_exact_pool_debts_and_retiring_write() {
    use cma_core_store::sandbox_transactions::retirement_seal::rules::{
        retirement_pool_claim_key, retirement_write_key,
    };

    let (sandbox, owner, kind) = retirement_pool_claim_key("sbx_10", "owner_20");
    assert_eq!(
        (sandbox, owner, kind.as_str()),
        ("sbx_10", "owner_20", "pool_claim_cleanup"),
    );
    let (sandbox, fence, status) = retirement_write_key("sbx_10", 42);
    assert_eq!(
        (sandbox, fence, status.as_str()),
        ("sbx_10", 42, "retiring")
    );
}

#[test]
fn retirement_waits_for_each_required_observation() {
    use RetirementFinality::{ArchivePending, DebtsClosed, PoolCleanupPending};
    use RetirementFinalityStep::{Pending, Publish, ReadArchive, ReadPoolCleanup};

    for (observed, next) in [
        (DebtsClosed(false), Pending),
        (DebtsClosed(true), ReadPoolCleanup),
        (PoolCleanupPending(true), Pending),
        (PoolCleanupPending(false), ReadArchive),
        (ArchivePending(true), Pending),
        (ArchivePending(false), Publish),
    ] {
        assert_eq!(retirement_finality_step(observed), next);
    }
}

#[test]
fn retirement_parent_keeps_the_original_decoder_refusal() {
    use cma_core_store::sandbox_transactions::retirement_seal::decode_retirement_parent;

    let refuse = decode_retirement_parent(doc! {}, |_| Err(SandboxStoreError::Conflict));
    assert!(matches!(
        refuse,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));

    let decode = |_: &mongodb::bson::Document| Ok(super::retained_decisions::sandbox());
    assert!(matches!(
        decode_retirement_parent(doc! {}, decode),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(message))) if message == "missing status"
    ));
    let lease = ActiveOpLease::successor(
        None,
        "retire".into(),
        MajorOpKind::RetireSandbox,
        "owner".into(),
        1000,
    )
    .unwrap();
    let row = doc! {
        "status": "retiring",
        "revision": 9_i64,
        "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
        "preserve": "this exact record",
    };
    let decoded = decode_retirement_parent(row.clone(), decode).unwrap();
    assert_eq!(decoded.status, SandboxStatus::Retiring);
    assert_eq!(decoded.revision, 9);
    assert_eq!(decoded.lease, Some(lease));
    assert_eq!(decoded.row, row);
    assert_eq!(decoded.aggregate.id.as_str(), "sbx_lifecycle");
    for missing in [
        doc! { "status": "retiring", "revision": 9_i64 },
        doc! { "status": "retiring", "revision": 9_i64, "op_lease": Bson::Null },
    ] {
        assert!(decode_retirement_parent(missing, decode)
            .unwrap()
            .lease
            .is_none());
    }
}

#[tokio::test]
async fn retirement_parent_driver_error_does_not_decode_a_row() {
    use cma_core_store::sandbox_transactions::retirement_seal::read_retirement_parent;
    use mongodb::{options::ClientOptions, Client};

    let mut options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    options.server_selection_timeout = Some(std::time::Duration::from_millis(20));
    let client = Client::with_options(options).unwrap();
    let rows = client.database("retirement_parent").collection("sandboxes");
    let mut session = client.start_session().await.unwrap();
    let result = read_retirement_parent(
        &rows,
        &mut session,
        &SandboxId("sbx_1".into()),
        &SubjectId::new("owner"),
        |_| panic!("no parent was read"),
    )
    .await;
    assert!(matches!(result, Err(ApplyError::Driver(_))));
}

#[test]
fn a_snapshot_checks_its_parent_before_the_lease_and_seal() {
    use cma_core_store::sandbox_transactions::retirement_seal::read_retirement_snapshot;
    use mongodb::bson::Document;

    let decode = |_: &Document| Ok(super::retained_decisions::sandbox());
    let never = |_: &RetirementReceipt, _: &Document, _: u64| panic!("the seal was not accepted");
    let missing = doc! {};
    let refused = read_retirement_snapshot(&missing, |_| Err(SandboxStoreError::Conflict), never);
    assert!(matches!(refused, Err(SandboxStoreError::Conflict)));
    for row in [
        missing,
        doc! { "op_lease": {} },
        doc! { "op_lease": Bson::Null },
    ] {
        assert!(matches!(
            read_retirement_snapshot(&row, decode, never),
            Err(SandboxStoreError::Corrupt(message)) if message == "invalid retirement lease"
        ));
    }

    let sandbox = super::retained_decisions::sandbox();
    let lease = ActiveOpLease::successor(
        None,
        "retire".into(),
        MajorOpKind::RetireSandbox,
        "manager".into(),
        1000,
    )
    .unwrap();
    let receipt = RetirementReceipt {
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        op_id: lease.op_id.clone(),
        op_fence: lease.op_fence,
        accepted_at_ms: 1000,
    };
    let row = doc! {
        "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
        "retirement_seal": {"receipt": mongodb::bson::serialize_to_document(&receipt).unwrap()},
        "retirement_expected_debt_groups": {"inventory": "exact"},
        "owner_slot_released": true,
    };
    let (parent, current, sealed, inventory) =
        read_retirement_snapshot(&row, decode, |read, debts: &Document, fence| {
            assert_eq!(read, &receipt);
            assert_eq!(debts, &doc! {"inventory": "exact"});
            assert_eq!(fence, lease.op_fence);
            Ok(())
        })
        .unwrap();
    assert_eq!(parent.id, sandbox.id);
    assert_eq!(current, lease);
    assert_eq!(sealed, receipt);
    assert_eq!(inventory, doc! {"inventory": "exact"});
    assert!(matches!(
        read_retirement_snapshot(&row, decode, |_, _: &Document, _| {
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        }),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn stored_seal_checks_lineage_before_origin_and_expected_debts() {
    use cma_core_store::sandbox_transactions::retirement_seal::read_retirement_seal;
    use mongodb::bson::Document;

    let sandbox = SandboxId("sbx_1".into());
    let owner = SubjectId::new("owner");
    let lease = ActiveOpLease::successor(
        None,
        "retire".into(),
        MajorOpKind::RetireSandbox,
        "manager".into(),
        1000,
    )
    .unwrap();
    let receipt = RetirementReceipt {
        sandbox_id: sandbox.clone(),
        owner: owner.clone(),
        op_id: lease.op_id.clone(),
        op_fence: lease.op_fence,
        accepted_at_ms: 1000,
    };
    let exact_receipt = mongodb::bson::serialize_to_document(&receipt).unwrap();
    let expected = doc! { "test_inventory": "same decoded value" };
    let mut original = doc! {
        "retirement_seal": { "receipt": exact_receipt.clone() },
        "retirement_expected_debt_groups": expected.clone(),
        "op_lease": {},
        "owner_slot_released": true,
    };
    let (read_receipt, read_debts) = read_retirement_seal(
        &original,
        &sandbox,
        &owner,
        &lease,
        |found_receipt, debts: &Document| {
            assert_eq!(found_receipt, &receipt);
            assert_eq!(debts, &expected);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(read_receipt, receipt);
    assert_eq!(read_debts, expected);
    assert!(matches!(
        read_retirement_seal(&original, &sandbox, &owner, &lease, |_, _: &Document| {
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        }),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));

    let refused_debts = |_: &RetirementReceipt, _: &Document| {
        panic!("a refused seal must not reach debt validation")
    };
    original.insert("op_lease", doc! { "admitted_fence": Bson::Null });
    assert!(matches!(
        read_retirement_seal(&original, &sandbox, &SubjectId::new("foreign"), &lease, refused_debts),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "retirement seal lineage disagrees"
    ));
    assert!(matches!(
        read_retirement_seal(&original, &sandbox, &owner, &lease, refused_debts),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "retirement admission fence is invalid"
    ));
    original.insert("op_lease", doc! {});
    original.insert("owner_slot_released", false);
    assert!(matches!(
        read_retirement_seal(&original, &sandbox, &owner, &lease, refused_debts),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "retirement seal lineage disagrees"
    ));
}

#[test]
fn retirement_debt_groups_keep_late_members_and_check_the_exact_supplement_origin() {
    use cma_core_store::sandbox_transactions::retirement_seal::rules::{
        retirement_credential_debt_route, retirement_debt_group_contains,
        retirement_home_release_expected, retirement_supplement_contains,
        retirement_supplement_key, RetirementCredentialDebtRoute, RetirementDebtIdentity,
        RetirementSealIdentity,
    };
    use cma_sandbox_domain::outbox_debt::{DebtRef, ExpectedDebtGroup, ExpectedDebtGroups};
    use cma_types::operation_keys::CompensationDebtKind::{CredentialRevoke, HomeStorageRelease};
    use mongodb::bson::Bson;

    let groups = ExpectedDebtGroups {
        home: ExpectedDebtGroup::Debts {
            debts: vec![
                DebtRef {
                    key: "home".into(),
                    kind: HomeStorageRelease,
                    origin_fence: 8,
                },
                DebtRef {
                    key: "home".into(),
                    kind: HomeStorageRelease,
                    origin_fence: 9,
                },
            ],
        },
        channel: ExpectedDebtGroup::NoEffect {
            evidence_id: "no-client-channel".into(),
        },
        credential: ExpectedDebtGroup::Debts {
            debts: vec![
                DebtRef {
                    key: "credential".into(),
                    kind: HomeStorageRelease,
                    origin_fence: 9,
                },
                DebtRef {
                    key: "credential".into(),
                    kind: CredentialRevoke,
                    origin_fence: 9,
                },
            ],
        },
    };
    assert!(retirement_home_release_expected(&groups, "home", 9));
    assert!(retirement_home_release_expected(&groups, "home", 8));
    assert!(!retirement_home_release_expected(&groups, "credential", 9));
    let candidate = RetirementDebtIdentity {
        key: "credential",
        kind: CredentialRevoke,
        fence: Some(9),
    };
    assert!(retirement_debt_group_contains(
        &groups.credential,
        candidate
    ));
    assert!(!retirement_debt_group_contains(&groups.channel, candidate));
    assert!(!retirement_debt_group_contains(
        &ExpectedDebtGroup::Debts { debts: Vec::new() },
        candidate,
    ));

    let sealed = RetirementSealIdentity {
        sandbox: "sandbox",
        owner: "owner",
        operation: "retirement",
        fence: 9,
    };
    let foreign = RetirementSealIdentity {
        fence: 10,
        ..sealed
    };
    let extra = RetirementDebtIdentity {
        key: "supplement",
        ..candidate
    };
    assert_eq!(
        retirement_credential_debt_route(&groups, candidate, sealed, Some(foreign)),
        RetirementCredentialDebtRoute::Expected,
    );
    assert_eq!(
        retirement_credential_debt_route(&groups, extra, sealed, Some(foreign)),
        RetirementCredentialDebtRoute::Refuse,
    );
    assert_eq!(
        retirement_credential_debt_route(&groups, extra, sealed, Some(sealed)),
        RetirementCredentialDebtRoute::ReadSupplement,
    );

    let mut keys = vec![Bson::Int64(9), Bson::String("different".into())];
    let next = |key: &Bson| retirement_supplement_key(key.as_str(), extra.key);
    assert!(!retirement_supplement_contains(&keys, next));
    keys.push(Bson::String(extra.key.into()));
    assert!(retirement_supplement_contains(&keys, next));
    keys.reverse();
    assert!(retirement_supplement_contains(&keys, next));

    use cma_core_store::sandbox_transactions::retirement_seal::authorizes_retirement_credential;
    let receipt = RetirementReceipt {
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId::new("owner"),
        op_id: "retirement".into(),
        op_fence: 9,
        accepted_at_ms: 1000,
    };
    let row = doc! { "retirement_credential_supplement_keys": [Bson::Int64(9), Bson::String("supplement".into())] };
    let allowed = |row: &mongodb::bson::Document, debt, origin| {
        authorizes_retirement_credential(row, &groups, &receipt, debt, origin)
    };
    assert!(allowed(&doc! {}, candidate, Some(foreign)));
    assert!(!allowed(&row, extra, Some(foreign)));
    assert!(!allowed(&row, extra, None));
    assert!(!allowed(&doc! {}, extra, Some(sealed)));
    assert!(!allowed(
        &doc! {"retirement_credential_supplement_keys": "supplement"},
        extra,
        Some(sealed)
    ));
    assert!(allowed(&row, extra, Some(sealed)));
}

#[test]
fn a_seal_reads_its_origin_only_for_its_own_parent() {
    use cma_core_store::sandbox_transactions::retirement_seal::rules::{
        retirement_seal_retained, RetirementSealIdentity,
    };

    let own = RetirementSealIdentity {
        sandbox: "sbx_1",
        owner: "owner",
        operation: "retire",
        fence: 7,
    };
    let foreign = RetirementSealIdentity {
        owner: "other",
        ..own
    };
    let retained = |sealed, origin: Result<u64, u8>, released| {
        let mut read = 0;
        let answer = retirement_seal_retained(
            sealed,
            own,
            MajorOpKind::RetireSandbox,
            || {
                read += 1;
                origin
            },
            released,
        );
        (answer, read)
    };
    assert_eq!(retained(own, Ok(7), Some(true)), (Ok(true), 1));
    assert_eq!(retained(own, Ok(6), Some(true)), (Ok(false), 1));
    assert_eq!(retained(own, Ok(7), Some(false)), (Ok(false), 1));
    assert_eq!(retained(own, Ok(7), None), (Ok(false), 1));
    assert_eq!(retained(own, Err(3), Some(true)), (Err(3), 1));
    assert_eq!(retained(foreign, Err(3), Some(true)), (Ok(false), 0));
}
