use super::*;
use cma_service_migrations::atomic_lifecycle::debt_key;
use mongodb::bson::Bson;

pub(super) async fn assert_migrated_home_requires_original_allocation_evidence() {
    let fixture = Fixture::open().await;
    fixture.migrate().await;
    let retire = origin("sandbox-migrated-home", 8);
    fixture
        .put_parent(&retire, "retiring", "retire_sandbox")
        .await;
    let proofs = [CREDENTIAL, CHANNEL].map(|kind| RetirementNoEffectProof {
        evidence_id: "fixture-no-owned-effect".into(),
        kind,
        owner_id: retire.owner_id.clone(),
        sandbox_id: retire.sandbox_id.clone(),
        op_id: retire.op_id.clone(),
        origin_fence: retire.op_fence,
    });
    fixture
        .sandboxes()
        .update_one(
            doc! {"_id": retire.sandbox_id.as_str()},
            doc! {"$set": {
                "retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&proofs).unwrap(),
            }},
        )
        .await
        .unwrap();
    let key = debt_key(retire.sandbox_id.as_str(), HOME.as_str(), 7);
    fixture
        .rows()
        .insert_one(doc! {
            "_id": &key, "debt_key": &key, "sandbox_id": retire.sandbox_id.as_str(),
            "owner_id": retire.owner_id.as_str(), "op_fence": 7_i64, "kind": HOME.as_str(),
            "shard_id": i32::from(retire.shard_id()), "status": "pending", "payload": {},
            "attempts": 0_i64, "next_attempt_at_ms": 1_i64, "created_at_ms": 1_i64,
        })
        .await
        .unwrap();

    let groups = ExpectedDebtGroups {
        credential: no_effect(),
        channel: no_effect(),
        home: ExpectedDebtGroup::Debts {
            debts: vec![DebtRef {
                key: key.clone(),
                kind: HOME,
                origin_fence: 7,
            }],
        },
    };
    fixture.sandboxes().update_one(doc! {"_id": retire.sandbox_id.as_str()},
        doc! {"$set": {"retirement_expected_debt_groups": mongodb::bson::serialize_to_document(&groups).unwrap()}}).await.unwrap();
    fn replace(payload: &mut Document, path: &str, value: impl Into<mongodb::bson::Bson>) {
        let (field, remaining) = path.split_once('.').unwrap_or((path, ""));
        if remaining.is_empty() {
            payload.insert(field, value);
        } else {
            replace(payload.get_document_mut(field).unwrap(), remaining, value);
        }
    }

    let scope =
        layer3_adapter::HomeVolumeScope::from_authority("fixture-store", &["fixture-scope"])
            .unwrap();
    let home_request = layer3_adapter::HomeVolumeRequest {
        volume_id: "fixture-volume".into(),
        sandbox_id: retire.sandbox_id.to_string(),
        policy: layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 1,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
        scope: Some(scope.clone()),
    };
    let mut request = mongodb::bson::serialize_to_document(&home_request).unwrap();
    let request_digest = home_request.computed_sha256();
    request.extend(doc! {
        "owner": FIXTURE_OWNER, "storage_reference": "fixture-home",
        "storage_generation": "fixture-generation", "request_sha256": &request_digest,
    });
    let complete = doc! {
        "legacy_home": {
            "request": &request,
            "receipt": {"volume_id": "fixture-volume", "sandbox_id": retire.sandbox_id.as_str(),
                "owner_id": FIXTURE_OWNER, "request_sha256": &request_digest,
                "scope": mongodb::bson::serialize_to_bson(&scope).unwrap(),
                "storage_reference": "fixture-home", "storage_generation": "fixture-generation"},
        },
        "home_pvc": "fixture-home",
    };
    let mut cases = vec![
        ("empty payload", doc! {}, false),
        ("home request and receipt agree", complete.clone(), true),
        (
            "U4b runtime only",
            doc! {"legacy_runtime": {
                "runtime_id": "fixture-runtime", "runtime_version": "fixture-image",
                "provision_generation": 2_i64, "bound_at": "2026-01-01T00:00:00Z",
            }},
            true,
        ),
        (
            "U4b reservation only",
            doc! {"legacy_runtime_provision": {
                "operation_id": "fixture-provision", "generation": 3_i64,
            }},
            true,
        ),
    ];
    for (field, contradictory_value) in [
        ("legacy_home.request.sandbox_id", "sandbox-foreign"),
        ("legacy_home.receipt.sandbox_id", "sandbox-foreign"),
        ("legacy_home.request.owner", "owner-foreign"),
        ("legacy_home.receipt.owner_id", "owner-foreign"),
        ("legacy_home.receipt.volume_id", "volume-foreign"),
        ("legacy_home.receipt.storage_reference", "home-foreign"),
        ("home_pvc", "home-foreign"),
        (
            "legacy_home.receipt.storage_generation",
            "generation-foreign",
        ),
        ("legacy_home.receipt.scope", "scope-foreign"),
        ("legacy_home.receipt.request_sha256", "digest-foreign"),
    ] {
        let mut payload = complete.clone();
        replace(&mut payload, field, contradictory_value);
        cases.push((field, payload, false));
    }
    for field in ["volume_id", "storage_generation"] {
        let mut payload = complete.clone();
        payload
            .get_document_mut("legacy_home")
            .unwrap()
            .get_document_mut("receipt")
            .unwrap()
            .remove(field);
        cases.push((field, payload, false));
    }
    let mut explicit_without_receipt = complete.clone();
    explicit_without_receipt
        .get_document_mut("legacy_home")
        .unwrap()
        .remove("receipt");
    cases.push((
        "explicit reference without receipt",
        explicit_without_receipt,
        false,
    ));

    let mut omitted_reference = complete.clone();
    omitted_reference.remove("home_pvc");
    cases.push((
        "receipt without an explicit reference",
        omitted_reference,
        true,
    ));

    let mut false_digest = complete;
    let invalid_digest = "b".repeat(64);
    replace(
        &mut false_digest,
        "legacy_home.request.request_sha256",
        &invalid_digest,
    );
    replace(
        &mut false_digest,
        "legacy_home.receipt.request_sha256",
        &invalid_digest,
    );
    cases.push((
        "both digests contradict canonical request",
        false_digest,
        false,
    ));

    let native_request = layer3_adapter::HomeVolumeRequest {
        policy: layer3_adapter::HomeVolumePolicy {
            mode: layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2,
            template_name: String::new(),
            template_generation: String::new(),
            ..home_request.policy.clone()
        },
        ..home_request
    };
    let home = mongodb::bson::serialize_to_document(&native_request).unwrap();
    let claim_request = doc! {
        "home": &home, "runtime_generation": 7_i64,
        "pool": {
            "name": "fixture-pool", "uid": "pool-uid", "template_name": "fixture-template",
            "template_uid": "template-uid", "config_sha256": "c".repeat(64),
            "spec": {"image": {"uri": format!("example.invalid/runtime@sha256:{}", "a".repeat(64)),
                    "labels": {
                        "dev.chrono.cma.runtime-contract": layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                        "dev.chrono.cma.runtime-bootstrap": layer3_adapter::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL,
                        "dev.chrono.cma.home-layout": layer3_adapter::runtime_versions::RUNTIME_HOME_LAYOUT_VERSION,
                    }},
                "cpu_millis": 1, "memory_mib": 1, "home": home.get_document("policy").unwrap()},
            "pod_policy": {"service_account": "fixture-runtime", "image_pull_secrets": []},
        },
    };
    let claim = doc! {"request": &claim_request, "name": "fixture-claim", "uid": "claim-uid",
    "resource_version": "1", "sandbox_name": "fixture-member"};
    let native = doc! {
        "home_pvc": "home-fixture-member",
        "legacy_home": {"request": &home,
            "native_pool": {"request": &claim_request, "claim": &claim,
                "cleanup": {"request": &claim_request, "claim": &claim,
                    "members": [{"name": "fixture-member", "uid": "member-uid", "pvc_uid": "fixture-pvc"}]}},
            "receipt": {"volume_id": "fixture-volume", "request_sha256": native_request.computed_sha256(),
                "storage_reference": "home-fixture-member", "storage_generation": "fixture-pvc",
                "native_authority": {"claim": &claim, "sandbox_uid": "member-uid", "pvc_uid": "fixture-pvc"}},
        },
    };
    cases.push((
        "native request, pool, claim and receipt agree",
        native.clone(),
        true,
    ));
    let mut invalid_native = native.clone();
    invalid_native
        .get_document_mut("legacy_home")
        .unwrap()
        .remove("native_pool");
    replace(
        &mut invalid_native,
        "legacy_home.receipt.native_authority.claim.request.runtime_generation",
        0_i64,
    );
    cases.push(("invalid embedded native generation", invalid_native, false));
    for (field, contradictory_value) in [
        (
            "legacy_home.native_pool.request.home.volume_id",
            "volume-foreign",
        ),
        ("legacy_home.native_pool.cleanup.claim.uid", "claim-foreign"),
        (
            "legacy_home.receipt.native_authority.claim.uid",
            "claim-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.claim.name",
            "claim-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.claim.sandbox_name",
            "member-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.claim.request.home.scope",
            "scope-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.claim.request.pool.uid",
            "pool-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.pvc_uid",
            "pvc-foreign",
        ),
        (
            "legacy_home.receipt.native_authority.sandbox_uid",
            "member-foreign",
        ),
    ] {
        let mut payload = native.clone();
        replace(&mut payload, field, contradictory_value);
        cases.push((field, payload, false));
    }

    use mongodb::bson::Bson;
    let mut cleaned_without_cleanup = native.clone();
    replace(
        &mut cleaned_without_cleanup,
        "legacy_home.native_pool.cleaned",
        true,
    );
    replace(
        &mut cleaned_without_cleanup,
        "legacy_home.native_pool.cleanup",
        Bson::Null,
    );
    cases.push(("cleaned without cleanup", cleaned_without_cleanup, false));
    for path in [
        "legacy_home.native_pool.cleanup.claim",
        "legacy_home.receipt.native_authority",
    ] {
        let mut payload = native.clone();
        replace(&mut payload, path, Bson::Null);
        cases.push((path, payload, false));
    }
    let mut duplicate_members = native.clone();
    let member = doc! {"name": "fixture-member", "uid": "member-uid", "pvc_uid": "fixture-pvc"};
    replace(
        &mut duplicate_members,
        "legacy_home.native_pool.cleanup.members",
        vec![Bson::Document(member.clone()), Bson::Document(member)],
    );
    cases.push(("duplicate cleanup members", duplicate_members, false));
    for claim_path in [
        "legacy_home.native_pool.claim",
        "legacy_home.native_pool.cleanup.claim",
        "legacy_home.receipt.native_authority.claim",
    ] {
        for field in ["name", "uid", "resource_version"] {
            let path = format!("{claim_path}.{field}");
            let mut payload = native.clone();
            replace(&mut payload, &path, "");
            cases.push((field, payload, false));
        }
    }
    for (runtime_id, generation, valid) in [
        ("agent-sandbox:fixture-member:member-uid", 7_i64, true),
        ("agent-sandbox:fixture-member:member-uid", 8_i64, false),
        ("agent-sandbox:fixture-member:replacement-uid", 8_i64, true),
        ("agent-sandbox:other-member:other-uid", 8_i64, true),
        ("agent-sandbox:fixture-member:", 8_i64, false),
        ("fixture-member", 8_i64, false),
    ] {
        let mut payload = native.clone();
        payload.insert(
            "legacy_runtime",
            doc! {"runtime_id": runtime_id, "provision_generation": generation},
        );
        cases.push((runtime_id, payload, valid));
    }

    for (case, payload, valid) in cases {
        fixture.rows().update_one(doc! {"_id": &key}, doc! {
            "$set": {"status": "pending", "payload": &payload}, "$unset": {"settlement": ""},
        }).await.unwrap();
        let candidates = fixture
            .store
            .due_in(&[retire.shard_id()], 1, 1)
            .await
            .unwrap();
        let expected = if valid {
            DebtPayload::MigratedHome(payload)
        } else {
            DebtPayload::Invalid(AttemptError::InvalidPayload)
        };
        assert_eq!(candidates[0].payload, expected, "{case}");
        fixture.rows().update_one(doc! {"_id": &key}, doc! {"$set": {
            "status": "settled", "settlement": {"at_ms": 2_i64, "evidence_id": "fixture-receipt"},
        }}).await.unwrap();

        let mut session = fixture.tx().await;
        let retirement = fixture
            .store
            .settled_for_fence(&mut session, &retire, &groups)
            .await
            .unwrap();
        let owner = fixture
            .store
            .settled_for_owner(&mut session, &retire.owner_id)
            .await
            .unwrap();
        assert_eq!(retirement.is_closed(), valid, "{case}");
        assert_eq!(owner, retirement, "{case}");
        if !valid {
            assert_eq!(retirement.unresolved, std::slice::from_ref(&key));
        }
        session.abort_transaction().await.unwrap();
    }
    fixture.cleanup().await;
}

async fn historical_row(
    fixture: &Fixture,
    origin: &Origin,
    kind: CompensationDebtKind,
    fence: u64,
    payload: Document,
) -> String {
    let key = debt_key(origin.sandbox_id.as_str(), kind.as_str(), fence);
    fixture
        .rows()
        .insert_one(doc! {
            "_id": &key, "debt_key": &key, "sandbox_id": origin.sandbox_id.as_str(),
            "owner_id": origin.owner_id.as_str(), "op_fence": fence as i64, "kind": kind.as_str(),
            "shard_id": i32::from(origin.shard_id()), "status": "pending", "payload": payload,
            "attempts": 0_i64, "next_attempt_at_ms": 1_i64, "created_at_ms": 1_i64,
        })
        .await
        .unwrap();
    key
}

async fn seal_groups(
    fixture: &Fixture,
    retire: &Origin,
    groups: &ExpectedDebtGroups,
    empty: &[CompensationDebtKind],
) {
    let proofs = empty
        .iter()
        .map(|kind| RetirementNoEffectProof {
            evidence_id: "fixture-no-owned-effect".into(),
            kind: *kind,
            owner_id: retire.owner_id.clone(),
            sandbox_id: retire.sandbox_id.clone(),
            op_id: retire.op_id.clone(),
            origin_fence: retire.op_fence,
        })
        .collect::<Vec<_>>();
    fixture.sandboxes().update_one(doc! {"_id": retire.sandbox_id.as_str()}, doc! {"$set": {
        "retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&proofs).unwrap(),
        "retirement_expected_debt_groups": mongodb::bson::serialize_to_document(groups).unwrap(),
    }}).await.unwrap();
}

pub(super) async fn assert_intervening_settlement_preserved(
    fixture: &Fixture,
    claim: &ClaimToken,
    key: &str,
    now: i64,
    outcome: AttemptResult,
) {
    let acquired = fixture.row(key).await;
    for changed in [
        doc! {"claim.invalid_metadata": true},
        doc! {"claim.member": [claim.member.as_str()]},
        doc! {"claim_revision": [claim.revision as i64]},
        doc! {"claim.expires_at_ms": [claim.expires_at_ms]},
    ] {
        fixture
            .rows()
            .update_one(doc! {"_id": key}, doc! {"$set": changed})
            .await
            .unwrap();
        let contradictory = fixture.row(key).await;
        assert_eq!(
            fixture
                .store
                .finish_claim(claim, outcome.clone(), now)
                .await
                .unwrap(),
            WriteDisposition::Superseded
        );
        assert_eq!(fixture.row(key).await, contradictory);
        fixture
            .rows()
            .replace_one(doc! {"_id": key}, acquired.clone())
            .await
            .unwrap();
    }
    let marker = doc! {"at_ms": now, "evidence_id": "intervening-receipt"};
    fixture
        .rows()
        .update_one(doc! {"_id": key}, doc! {"$set": {"settlement": &marker}})
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .finish_claim(claim, outcome, now)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    let row = fixture.row(key).await;
    assert_eq!(row.get_document("settlement").unwrap(), &marker);
    assert_eq!(row.get_str("status").unwrap(), "pending");
    fixture
        .rows()
        .update_one(doc! {"_id": key}, doc! {"$unset": {"settlement": ""}})
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_retirement_only_orders_comparable_fences() {
    let fixture = Fixture::open().await;
    let retire = origin("sandbox-fence-domains", 8);
    fixture
        .put_parent(&retire, "retiring", "retire_sandbox")
        .await;
    for fence in [7, 8, 9] {
        let historical = historical_row(
            &fixture,
            &retire,
            HOME,
            fence,
            doc! {"legacy_runtime": {"runtime_id": "fixture-runtime"}},
        )
        .await;
        fixture.rows().update_one(doc! {"_id": &historical}, doc! {"$set": {
            "status": "settled", "settlement": {"at_ms": 4_i64, "evidence_id": "fixture-home-finality"},
        }}).await.unwrap();
        let child = Origin {
            resource: DebtResource::Workspace(layer2_core::WorkspaceId(format!(
                "workspace-{fence}"
            ))),
            op_fence: fence,
            write_fence: fence,
            op_id: format!("child-{fence}"),
            ..retire.clone()
        };
        let native = if fence == retire.op_fence {
            retire.clone()
        } else {
            origin(retire.sandbox_id.as_str(), fence)
        };
        let target = mongodb::bson::serialize_to_bson(&[UnbindTarget {
            channel_id: "fixture-channel".into(),
            connection_ref: "fixture-connection".into(),
            binding_id: "fixture-binding".into(),
            version: 1,
        }])
        .unwrap();
        for (scope, resource) in [(&child, "workspace"), (&native, "sandbox")] {
            let id = match &scope.resource {
                DebtResource::Workspace(id) => id.as_str(),
                DebtResource::Sandbox(id) => id.as_str(),
                _ => unreachable!(),
            };
            let key = scope.debt_key(CHANNEL);
            fixture.rows().insert_one(doc! {
                "_id": &key, "debt_key": &key, "owner_id": retire.owner_id.as_str(),
                "sandbox_id": retire.sandbox_id.as_str(), "resource_id": id, "resource_kind": resource,
                "op_id": &scope.op_id, "op_fence": fence as i64, "kind": CHANNEL.as_str(), "status": "settled",
                "shard_id": i32::from(retire.shard_id()), "attempts": 1_i64, "next_attempt_at_ms": 1_i64,
                "created_at_ms": 1_i64, "payload": {"targets": &target},
                "settlement": {"at_ms": 4_i64, "evidence_id": "fixture-channel-finality"},
            }).await.unwrap();
        }
        let expected = ExpectedDebtGroups {
            credential: no_effect(),
            channel: ExpectedDebtGroup::Debts {
                debts: vec![debt(&child, CHANNEL), debt(&native, CHANNEL)],
            },
            home: ExpectedDebtGroup::Debts {
                debts: vec![DebtRef {
                    key: historical.clone(),
                    kind: HOME,
                    origin_fence: fence,
                }],
            },
        };
        seal_groups(&fixture, &retire, &expected, &[CREDENTIAL]).await;
        if fence < retire.op_fence {
            let mut substituted = expected.clone();
            substituted.channel = ExpectedDebtGroup::Debts {
                debts: vec![debt(&native, CHANNEL)],
            };
            let mut session = fixture.tx().await;
            assert!(matches!(
                fixture
                    .store
                    .settled_for_fence(&mut session, &retire, &substituted)
                    .await,
                Err(WriterError::DuplicateConflict)
            ));
            session.abort_transaction().await.unwrap();
            fixture
                .sandboxes()
                .update_one(
                    doc! {"_id": retire.sandbox_id.as_str()},
                    doc! {"$unset": {"retirement_expected_debt_groups": ""}},
                )
                .await
                .unwrap();
            let mut session = fixture.tx().await;
            assert!(matches!(
                fixture
                    .store
                    .settled_for_fence(&mut session, &retire, &substituted)
                    .await,
                Err(WriterError::Invalid(
                    "missing sealed retirement debt groups"
                ))
            ));
            session.abort_transaction().await.unwrap();
            fixture.put_retirement_groups(&retire, &expected).await;
        }
        let mut session = fixture.tx().await;
        let gate = fixture
            .store
            .settled_for_fence(&mut session, &retire, &expected)
            .await
            .unwrap();
        assert_eq!(gate.is_closed(), fence <= retire.op_fence);
        if fence > retire.op_fence {
            assert_eq!(gate.unresolved, [native.debt_key(CHANNEL)]);
        }
        let mut unrelated = expected.clone();
        unrelated.home = ExpectedDebtGroup::Debts {
            debts: vec![debt(&origin("unrelated-sandbox", fence), HOME)],
        };
        assert!(matches!(
            fixture
                .store
                .settled_for_fence(&mut session, &retire, &unrelated)
                .await,
            Err(WriterError::DuplicateConflict)
        ));
        session.abort_transaction().await.unwrap();
    }
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_preemption_requires_proof_of_every_skipped_fence() {
    let fixture = Fixture::open().await;
    for (reserved, final_fence) in [(false, 9), (true, 10)] {
        let id = if reserved {
            "reserved-gap"
        } else {
            "unreserved-gap"
        };
        let previous = origin(id, 7);
        let guard = fixture.guard(&previous, reserved).await;
        let retire = origin(id, final_fence);
        let mut references = Vec::new();
        for fence in 8..final_fence {
            let key = historical_row(
                &fixture,
                &retire,
                HOME,
                fence,
                doc! {"legacy_runtime": {"runtime_id": "fixture-runtime"}},
            )
            .await;
            references.push(DebtRef {
                key,
                kind: HOME,
                origin_fence: fence,
            });
        }
        let mut session = fixture.tx().await;
        for fence in 8..=final_fence {
            let advancing = Origin {
                op_fence: fence,
                write_fence: fence,
                ..retire.clone()
            };
            assert_eq!(
                preempt_with_fence(
                    &fixture.sandboxes(),
                    &mut session,
                    id,
                    lease(&advancing, "retire_sandbox"),
                    doc! {"$set": {"status": "retiring", "owner_slot_released": true}},
                )
                .await
                .unwrap(),
                PreemptionOutcome::Applied { fence }
            );
        }
        assert!(matches!(
            fixture
                .store
                .transfer_mint_guard(&mut session, &guard, &retire, &[], 4)
                .await,
            Err(WriterError::Superseded)
        ));
        let proof = doc! {
            "predecessor_op_id": &previous.op_id, "predecessor_write_fence": 7_i64,
            "retire_op_id": &retire.op_id, "retire_fence": final_fence as i64,
            "reserved_debts": mongodb::bson::serialize_to_bson(&references).unwrap(),
        };
        let mut wrong_predecessor = proof.clone();
        wrong_predecessor.insert("predecessor_op_id", "stale-operation");
        let mut incomplete = proof.clone();
        incomplete.insert(
            "reserved_debts",
            mongodb::bson::serialize_to_bson(&references[..references.len() - 1]).unwrap(),
        );
        let mut wrong_kind = references;
        wrong_kind.last_mut().unwrap().kind = CHANNEL;
        let mut foreign = proof.clone();
        foreign.insert(
            "reserved_debts",
            mongodb::bson::serialize_to_bson(&wrong_kind).unwrap(),
        );
        for (evidence, stale) in [
            (wrong_predecessor, true),
            (incomplete, false),
            (foreign, false),
        ] {
            fixture
                .transition(
                    &mut session,
                    &retire,
                    "retiring",
                    doc! {
                        "retirement_preemption": evidence,
                    },
                )
                .await;
            let result = fixture
                .store
                .transfer_mint_guard(&mut session, &guard, &retire, &[], 4)
                .await;
            assert!(if stale {
                matches!(result, Err(WriterError::Superseded))
            } else {
                matches!(result, Err(WriterError::Invalid(_)))
            });
        }
        fixture
            .transition(
                &mut session,
                &retire,
                "retiring",
                doc! {"retirement_preemption": proof},
            )
            .await;
        let mut stale_guard = guard.clone();
        stale_guard.origin.write_fence = final_fence - 1;
        assert!(matches!(
            fixture
                .store
                .transfer_mint_guard(&mut session, &stale_guard, &retire, &[], 4)
                .await,
            Err(WriterError::Superseded)
        ));
        let group = fixture
            .store
            .transfer_mint_guard(&mut session, &guard, &retire, &[], 4)
            .await
            .unwrap();
        assert_eq!(group.debts.len(), 1 + usize::from(reserved));
        let row = fixture
            .rows()
            .find_one(doc! {"_id": &guard.debt_key})
            .session(&mut session)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_str("status").unwrap(), "settled");
        session.commit_transaction().await.unwrap();
        let mut replay = fixture.tx().await;
        assert_eq!(
            fixture
                .store
                .transfer_mint_guard(&mut replay, &guard, &retire, &[], 5)
                .await
                .unwrap(),
            group
        );
        replay.commit_transaction().await.unwrap();
    }
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_exhaustion_and_unobserved_issuance_stay_visible() {
    let fixture = Fixture::open().await;
    let retire = origin("sandbox-counter", 8);
    let keys = [
        historical_row(
            &fixture,
            &retire,
            CREDENTIAL,
            1,
            doc! {"legacy_provider_key_ids": ["fixture-key"]},
        )
        .await,
        historical_row(
            &fixture,
            &retire,
            CREDENTIAL,
            2,
            doc! {"legacy_provider_key_ids": ["fixture-key"]},
        )
        .await,
        historical_row(
            &fixture,
            &retire,
            CREDENTIAL,
            3,
            doc! {"legacy_provider_key_ids": ["fixture-key"]},
        )
        .await,
        historical_row(
            &fixture,
            &retire,
            CREDENTIAL,
            4,
            doc! {"legacy_provider_key_ids": ["fixture-key"]},
        )
        .await,
        historical_row(
            &fixture,
            &retire,
            CREDENTIAL,
            5,
            doc! {"legacy_unobserved": true},
        )
        .await,
        historical_row(
            &fixture,
            &retire,
            CREDENTIAL,
            6,
            doc! {"legacy_provider_key_ids": ["fixture-key"]},
        )
        .await,
    ];
    for ((field, number), key) in [
        ("attempts", i64::MAX),
        ("claim_revision", i64::MAX),
        ("attempts", i64::MAX - 1),
        ("claim_revision", i64::MAX - 1),
    ]
    .into_iter()
    .zip(&keys)
    {
        fixture
            .rows()
            .update_one(
                doc! {"_id": key},
                doc! {"$set": Document::from_iter([(field.to_owned(), number.into())])},
            )
            .await
            .unwrap();
    }
    let now = fixture.server_ms().await;
    let candidates = fixture
        .store
        .due_in(&[retire.shard_id()], now, 32)
        .await
        .unwrap();
    for (index, key) in keys.iter().enumerate() {
        let candidate = candidates
            .iter()
            .find(|candidate| &candidate.debt_key == key)
            .unwrap();
        let claimed = fixture
            .store
            .claim_in(candidate, "fixture-member", now, now + 60_000)
            .await
            .unwrap();
        if index < 2 {
            assert_eq!(
                claimed,
                ClaimOutcome::Isolated(AttemptError::CounterExhausted)
            );
            assert_eq!(
                fixture
                    .store
                    .claim_in(candidate, "other-member", now, now + 60_000)
                    .await
                    .unwrap(),
                ClaimOutcome::Superseded
            );
            continue;
        }
        let ClaimOutcome::Claimed(claim) = claimed else {
            panic!("expected live claim");
        };
        let settlement = AttemptResult::Settled {
            evidence_id: "fixture-key-revoked".into(),
        };
        if index == 4 {
            assert!(matches!(
                fixture
                    .store
                    .finish_claim(&claim, settlement.clone(), now)
                    .await,
                Err(WriterError::Invalid(_))
            ));
        }
        let (result, status) = match index {
            2 | 3 => (
                AttemptResult::Retry {
                    next_attempt_at_ms: now + 1,
                    error: AttemptError::Unavailable,
                },
                OutboxStatus::DeadLetter,
            ),
            4 => (
                AttemptResult::Retry {
                    next_attempt_at_ms: now + 1,
                    error: AttemptError::ProofUnavailable,
                },
                OutboxStatus::Pending,
            ),
            _ => (settlement, OutboxStatus::Settled),
        };
        assert_eq!(
            fixture
                .store
                .finish_claim(&claim, result.clone(), now)
                .await
                .unwrap(),
            WriteDisposition::Applied(status)
        );
        assert_eq!(
            fixture
                .store
                .finish_claim(&claim, result, now)
                .await
                .unwrap(),
            WriteDisposition::Superseded
        );
    }
    assert_eq!(
        fixture.row(&keys[2]).await.get_i64("attempts").unwrap(),
        i64::MAX
    );
    assert_eq!(
        fixture
            .row(&keys[3])
            .await
            .get_i64("claim_revision")
            .unwrap(),
        i64::MAX
    );
    assert!(fixture
        .store
        .due_in(&[retire.shard_id()], now + 1, 32)
        .await
        .unwrap()
        .iter()
        .any(|row| row.debt_key == keys[4]));
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_guard_resolution_requires_linked_native_authority() {
    let fixture = Fixture::open().await;
    let original = origin("sandbox-guard-authority", 7);
    let guard = fixture.guard(&original, true).await;
    let retire = origin(original.sandbox_id.as_str(), 8);
    let mut session = fixture.tx().await;
    assert_eq!(
        preempt_with_fence(
            &fixture.sandboxes(),
            &mut session,
            retire.sandbox_id.as_str(),
            lease(&retire, "retire_sandbox"),
            doc! {"$set": {"status": "retiring", "owner_slot_released": true}}
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied { fence: 8 }
    );
    let group = fixture
        .store
        .transfer_mint_guard(&mut session, &guard, &retire, &[], 3)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    let expected = ExpectedDebtGroups {
        credential: ExpectedDebtGroup::Debts { debts: group.debts },
        channel: no_effect(),
        home: no_effect(),
    };
    seal_groups(&fixture, &retire, &expected, &[CHANNEL, HOME]).await;
    let key = retire.debt_key(CREDENTIAL);
    let original_row = fixture.row(&guard.debt_key).await;
    let pending = fixture.row(&key).await;
    let now = fixture.server_ms().await;
    let candidate = fixture
        .store
        .due_in(&[retire.shard_id()], now, 1)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let ClaimOutcome::Claimed(token) = fixture
        .store
        .claim_in(&candidate, "fixture-member", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected claim");
    };
    let evidence = AttemptResult::Settled {
        evidence_id: "fixture-mint-closure".into(),
    };
    assert_intervening_settlement_preserved(&fixture, &token, &key, now, evidence.clone()).await;
    fixture
        .rows()
        .update_one(
            doc! {"_id": &guard.debt_key},
            doc! {"$set": {"payload.extra": true}},
        )
        .await
        .unwrap();
    assert!(matches!(
        fixture
            .store
            .finish_claim(&token, evidence.clone(), now)
            .await,
        Err(WriterError::Invalid(_))
    ));
    fixture
        .rows()
        .replace_one(doc! {"_id": &guard.debt_key}, original_row.clone())
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .finish_claim(&token, evidence, now)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let settled = fixture.row(&key).await;
    for (target, changes) in [
        (
            &key,
            doc! {"guard_resolution": {"kind": "rollback_activated"}},
        ),
        (&key, doc! {"source_guard": "a".repeat(64)}),
        (
            &guard.debt_key,
            doc! {"payload": {"mint_op_id": guard.mint_key.as_str(), "extra": true}},
        ),
        (
            &guard.debt_key,
            doc! {"payload": {"mint_op_id": "foreign-mint"}},
        ),
        (
            &guard.debt_key,
            doc! {"prepared": {"provider_identity": "foreign-provider", "request_digest": "a".repeat(64)}},
        ),
    ] {
        fixture
            .rows()
            .replace_one(doc! {"_id": &key}, pending.clone())
            .await
            .unwrap();
        fixture
            .rows()
            .update_one(doc! {"_id": target}, doc! {"$set": changes})
            .await
            .unwrap();
        assert_eq!(
            fixture
                .store
                .due_in(&[retire.shard_id()], now, 1)
                .await
                .unwrap()[0]
                .payload,
            DebtPayload::Invalid(AttemptError::InvalidPayload)
        );
        fixture
            .rows()
            .update_one(
                doc! {"_id": &key},
                doc! {"$set": {
                    "status": "settled", "settlement": settled.get_document("settlement").unwrap(),
                }},
            )
            .await
            .unwrap();
        let mut session = fixture.tx().await;
        assert!(!fixture
            .store
            .settled_for_fence(&mut session, &retire, &expected)
            .await
            .unwrap()
            .is_closed());
        assert!(!fixture
            .store
            .settled_for_owner(&mut session, &retire.owner_id)
            .await
            .unwrap()
            .is_closed());
        session.abort_transaction().await.unwrap();
        fixture
            .rows()
            .replace_one(doc! {"_id": &guard.debt_key}, original_row.clone())
            .await
            .unwrap();
    }
    fixture
        .rows()
        .replace_one(doc! {"_id": &key}, settled)
        .await
        .unwrap();
    let mut session = fixture.tx().await;
    assert!(fixture
        .store
        .settled_for_fence(&mut session, &retire, &expected)
        .await
        .unwrap()
        .is_closed());
    assert!(fixture
        .store
        .settled_for_owner(&mut session, &retire.owner_id)
        .await
        .unwrap()
        .is_closed());
    session.abort_transaction().await.unwrap();
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_quota_keeps_the_first_release_across_takeover_and_retire() {
    let fixture = Fixture::open().await;
    let malformed = [
        ("sandbox-array-owner", doc! {"owner": [FIXTURE_OWNER]}),
        (
            "sandbox-array-release",
            doc! {"owner_slot_released": [true]},
        ),
        ("sandbox-numeric-release", doc! {"owner_slot_released": 1}),
    ];
    for (id, fields) in &malformed {
        fixture
            .put_parent(&origin(id, 2), "retiring", "retire_sandbox")
            .await;
        fixture
            .sandboxes()
            .update_one(doc! {"_id": id}, doc! {"$set": fields})
            .await
            .unwrap();
    }
    for (id, changed_operation, historical) in [
        ("sandbox-taken-over", false, false),
        ("sandbox-later-retire", true, false),
        ("sandbox-migrated-then-retiring", true, true),
    ] {
        let mut release = origin(id, 7);
        release.op_id = format!("fixture-release-{id}");
        let custody = match (changed_operation, historical) {
            (_, true) => Origin {
                write_fence: 2,
                ..origin(id, 1)
            },
            (true, false) => origin(id, 10),
            (false, false) => Origin {
                write_fence: 10,
                ..release.clone()
            },
        };
        fixture
            .put_parent(&custody, "retiring", "retire_sandbox")
            .await;
        let release_op = (!historical).then_some(release.op_id.as_str());
        let mut fields = doc! {
            "owner_slot_release_origin": {"op_id": release_op, "op_fence": 7_i64},
        };
        if historical {
            fields.insert("record.work.next_fence", 8_i64);
        }
        fixture
            .sandboxes()
            .update_one(doc! {"_id": id}, doc! {"$set": fields})
            .await
            .unwrap();
        for count in [1, 0] {
            let mut session = fixture.tx().await;
            fixture
                .db
                .collection::<Document>("sandbox_admissions")
                .update_one(
                    doc! {"_id": release.owner_id.as_str()},
                    doc! {"$inc": {"fence": 1_i64}},
                )
                .upsert(true)
                .session(&mut session)
                .await
                .unwrap();
            assert_eq!(
                fixture
                    .store
                    .offset_quota_release(&mut session, &release.owner_id)
                    .await
                    .unwrap(),
                count
            );
            session.commit_transaction().await.unwrap();
        }
        let row = fixture
            .sandboxes()
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        let receipt = row.get_document("quota_release_acknowledgement").unwrap();
        match release_op {
            Some(op_id) => assert_eq!(receipt.get_str("op_id").unwrap(), op_id),
            None => assert_eq!(receipt.get("op_id"), Some(&Bson::Null)),
        }
        assert_eq!(receipt.get_i64("origin_fence").unwrap(), 7);
    }
    for (id, _) in malformed {
        let row = fixture
            .sandboxes()
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        assert!(!row.contains_key("quota_release_acknowledgement"));
    }
    fixture.cleanup().await;
}

fn home_reservation(origin: &Origin) -> layer3_adapter::agent_sandbox::NativePoolCleanup {
    let home_policy = doc! {"mode": "native_vct_full_home_v2", "storage_class": "fixture-storage", "capacity_gib": 1};
    let home = doc! {"sandbox_id": origin.sandbox_id.as_str(), "volume_id": "fixture-volume", "policy": &home_policy};
    mongodb::bson::deserialize_from_document(doc! {
        "request": {"home": &home, "runtime_generation": 7_i64, "pool": {
            "name": "fixture-pool", "uid": "pool-uid", "template_name": "fixture-template",
            "template_uid": "template-uid", "config_sha256": "c".repeat(64),
            "spec": {"image": {"uri": format!("example.invalid/runtime@sha256:{}", "a".repeat(64)),
                "labels": {
                    "dev.chrono.cma.runtime-contract": layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                    "dev.chrono.cma.runtime-bootstrap": layer3_adapter::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL,
                    "dev.chrono.cma.home-layout": layer3_adapter::runtime_versions::RUNTIME_HOME_LAYOUT_VERSION,
                }}, "cpu_millis": 1, "memory_mib": 1, "home": home_policy},
            "pod_policy": {"service_account": "fixture-runtime", "image_pull_secrets": []},
        }}, "claim": null, "members": [],
    }).unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_home_group_preserves_each_original_allocation() {
    let fixture = Fixture::open().await;
    fixture.migrate().await;
    let retire = origin("sandbox-home-group", 8);
    fixture
        .put_parent(&retire, "retiring", "retire_sandbox")
        .await;
    let request = layer3_adapter::HomeVolumeRequest {
        volume_id: "confirmed-volume".into(),
        sandbox_id: retire.sandbox_id.to_string(),
        policy: layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 1,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
        scope: None,
    };
    let receipt = layer3_adapter::HomeVolumeReceipt {
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: "original-storage".into(),
        storage_generation: "storage-generation".into(),
        native_authority: None,
    };
    let confirmed = HomeTarget {
        allocation_id: receipt.storage_reference.clone(),
        allocation_uid: receipt.storage_generation.clone(),
        home: request,
        receipt: Some(receipt),
    };
    let reservation = home_reservation(&retire);
    let mut targets = vec![
        HomeReleaseTarget::Reservation(Box::new(reservation.clone())),
        HomeReleaseTarget::Confirmed(Box::new(confirmed.clone())),
    ];
    let key = retire.debt_key(HOME);
    for (id, uid) in [
        ("wrong-storage", confirmed.allocation_uid.as_str()),
        (confirmed.allocation_id.as_str(), "wrong-generation"),
    ] {
        let mut malformed = confirmed.clone();
        malformed.allocation_id = id.to_owned();
        malformed.allocation_uid = uid.to_owned();
        let mut tx = fixture.tx().await;
        assert!(matches!(
            fixture
                .store
                .upsert_pending(
                    &mut tx,
                    &retire,
                    &[PendingIntent::HomeStorageRelease(Box::new(malformed))],
                    3
                )
                .await,
            Err(WriterError::Invalid(_))
        ));
        tx.abort_transaction().await.unwrap();
    }
    let mut tx = fixture.tx().await;
    assert_eq!(
        fixture
            .store
            .upsert_pending(
                &mut tx,
                &retire,
                &[PendingIntent::HomeReleaseGroup(targets.clone())],
                3
            )
            .await
            .unwrap(),
        [InsertOutcome::Inserted]
    );
    targets.reverse();
    assert_eq!(
        fixture
            .store
            .upsert_pending(
                &mut tx,
                &retire,
                &[PendingIntent::HomeReleaseGroup(targets.clone())],
                4
            )
            .await
            .unwrap(),
        [InsertOutcome::Existing(OutboxStatus::Pending)]
    );
    assert!(matches!(
        fixture
            .store
            .upsert_pending(
                &mut tx,
                &retire,
                &[PendingIntent::HomeReleaseGroup(targets[..1].to_vec())],
                5
            )
            .await,
        Err(WriterError::DuplicateConflict)
    ));
    tx.commit_transaction().await.unwrap();
    assert_eq!(fixture.rows().count_documents(doc! {}).await.unwrap(), 1);
    let groups = ExpectedDebtGroups {
        credential: no_effect(),
        channel: no_effect(),
        home: ExpectedDebtGroup::Debts {
            debts: vec![debt(&retire, HOME)],
        },
    };
    seal_groups(&fixture, &retire, &groups, &[CREDENTIAL, CHANNEL]).await;
    let now = fixture.server_ms().await;
    let stored = fixture.row(&key).await;
    fixture
        .rows()
        .update_one(
            doc! {"_id": &key},
            doc! {"$set": {
                "payload.targets.0.target.allocation_uid": "unrelated-storage-generation",
            }},
        )
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .due_in(&[retire.shard_id()], now, 1)
            .await
            .unwrap()[0]
            .payload,
        DebtPayload::Invalid(AttemptError::InvalidPayload)
    );
    fixture
        .rows()
        .replace_one(doc! {"_id": &key}, stored)
        .await
        .unwrap();
    let candidate = fixture
        .store
        .due_in(&[retire.shard_id()], now, 1)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(candidate.payload, DebtPayload::HomeGroup(targets.clone()));
    let ClaimOutcome::Claimed(claim) = fixture
        .store
        .claim_in(&candidate, "fixture-claim", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected group claim");
    };
    let finality = vec![
        HomeReleaseFinality {
            target: HomeReleaseTarget::Confirmed(Box::new(confirmed)),
            evidence_id: "confirmed-absence".into(),
            dispatched: None,
            observed: None,
        },
        HomeReleaseFinality {
            target: HomeReleaseTarget::Reservation(Box::new(reservation.clone())),
            evidence_id: "unclaimed-reservation".into(),
            dispatched: None,
            observed: Some(reservation),
        },
    ];
    for invalid in [
        AttemptResult::Settled {
            evidence_id: "generic".into(),
        },
        AttemptResult::HomeGroupSettled {
            finality: finality[..1].to_vec(),
        },
    ] {
        assert!(matches!(
            fixture.store.finish_claim(&claim, invalid, now).await,
            Err(WriterError::Invalid(_))
        ));
    }
    assert_eq!(
        fixture
            .store
            .finish_claim(
                &claim,
                AttemptResult::HomeGroupSettled {
                    finality: finality.clone()
                },
                now
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    for (evidence, closed) in [(finality[..1].to_vec(), false), (finality, true)] {
        fixture.rows().update_one(doc! {"_id": &key}, doc! {"$set": {
            "settlement.home_group_finality": mongodb::bson::serialize_to_bson(&evidence).unwrap(),
        }}).await.unwrap();
        let mut tx = fixture.tx().await;
        let gate = fixture
            .store
            .settled_for_fence(&mut tx, &retire, &groups)
            .await
            .unwrap();
        let owner = fixture
            .store
            .settled_for_owner(&mut tx, &retire.owner_id)
            .await
            .unwrap();
        assert_eq!(gate.is_closed(), closed);
        assert_eq!(owner.is_closed(), closed);
        tx.abort_transaction().await.unwrap();
    }
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI replica set"]
async fn d1_outbox_home_reservation_replays_through_original_allocation_observation() {
    use layer3_adapter::agent_sandbox::{NativePoolClaim, NativePoolHomeOrigin, NativePoolMember};
    use layer3_adapter::HomeVolumeReceipt;
    let fixture = Fixture::open().await;
    let mut home_keys = Vec::new();
    for (id, status, kind) in [
        ("sandbox-reserved-rollback", "failed", "provision_sandbox"),
        ("sandbox-reserved-retire", "retiring", "retire_sandbox"),
    ] {
        let origin = origin(id, 7);
        fixture.put_parent(&origin, status, kind).await;
        if status == "failed" {
            fixture
                .sandboxes()
                .update_one(
                    doc! {"_id": id},
                    doc! {"$set": {"op_lease.phase": "fencing_rollback"}},
                )
                .await
                .unwrap();
        }
        let initial = home_reservation(&origin);
        let mut observed = initial.clone();
        let claim = NativePoolClaim {
            request: initial.request.clone(),
            name: "fixture-claim".into(),
            uid: "fixture-claim-uid".into(),
            resource_version: "1".into(),
            sandbox_name: Some("fixture-member".into()),
        };
        observed.claim = Some(claim.clone());
        observed.members.push(NativePoolMember {
            name: "fixture-member".into(),
            uid: "member-uid".into(),
            pvc_uid: Some("fixture-pvc".into()),
        });
        let intent = PendingIntent::HomeReservationRelease(Box::new(initial.clone()));
        payable(&fixture, &origin, intent.clone()).await;
        let key = origin.debt_key(HOME);
        let initial_row = fixture.row(&key).await;
        let malformed: Vec<_> = ["name", "uid", "resource_version"]
            .into_iter()
            .map(|field| {
                let mut invalid = observed.clone();
                let claim = invalid.claim.as_mut().unwrap();
                match field {
                    "name" => claim.name.clear(),
                    "uid" => claim.uid.clear(),
                    _ => claim.resource_version.clear(),
                }
                (field, invalid)
            })
            .collect();
        for (_, invalid) in &malformed {
            let mut session = fixture.tx().await;
            assert!(matches!(
                fixture
                    .store
                    .upsert_pending(
                        &mut session,
                        &origin,
                        &[PendingIntent::HomeReservationRelease(Box::new(
                            invalid.clone()
                        ))],
                        4,
                    )
                    .await,
                Err(WriterError::Invalid(_))
            ));
            session.abort_transaction().await.unwrap();
            fixture.rows().update_one(
                doc! {"_id": &key},
                doc! {"$set": {"payload.reservation": mongodb::bson::serialize_to_document(invalid).unwrap()}},
            ).await.unwrap();
            let due = fixture
                .store
                .due_in(&[origin.shard_id()], 4, 32)
                .await
                .unwrap();
            assert_eq!(
                due.iter().find(|row| row.debt_key == key).unwrap().payload,
                DebtPayload::Invalid(AttemptError::InvalidPayload)
            );
        }
        fixture
            .rows()
            .replace_one(doc! {"_id": &key}, initial_row)
            .await
            .unwrap();
        let mut session = fixture.tx().await;
        assert_eq!(
            fixture
                .store
                .upsert_pending(&mut session, &origin, std::slice::from_ref(&intent), 4)
                .await
                .unwrap(),
            [InsertOutcome::Existing(OutboxStatus::Pending)]
        );
        let observed_update = PendingIntent::HomeReservationRelease(Box::new(observed.clone()));
        assert!(matches!(
            fixture
                .store
                .upsert_pending(&mut session, &origin, &[observed_update], 4)
                .await,
            Err(WriterError::DuplicateConflict)
        ));
        let receipt = HomeVolumeReceipt {
            native_authority: Some(Box::new(NativePoolHomeOrigin {
                claim,
                sandbox_uid: "member-uid".into(),
                pvc_uid: "fixture-pvc".into(),
            })),
            volume_id: initial.request.home.volume_id.clone(),
            request_sha256: initial.request.home.computed_sha256(),
            storage_reference: "home-fixture-member".into(),
            storage_generation: "fixture-pvc".into(),
        };
        let confirmed = HomeTarget {
            allocation_id: "fixture-member".into(),
            allocation_uid: "foreign-member".into(),
            home: initial.request.home.clone(),
            receipt: Some(receipt),
        };
        assert!(matches!(
            fixture
                .store
                .upsert_pending(
                    &mut session,
                    &origin,
                    &[PendingIntent::HomeStorageRelease(Box::new(confirmed))],
                    4
                )
                .await,
            Err(WriterError::Invalid(_))
        ));
        session.abort_transaction().await.unwrap();
        home_keys.push(key.clone());
        let now = fixture.server_ms().await;
        let candidates = fixture
            .store
            .due_in(&[origin.shard_id()], now, 32)
            .await
            .unwrap();
        let candidate = candidates
            .iter()
            .find(|candidate| candidate.debt_key == key)
            .unwrap();
        assert_eq!(
            candidate.payload,
            DebtPayload::HomeReservation(Box::new(initial.clone()))
        );
        let effect = candidate
            .effect_key("home-release", "fixture-volume")
            .unwrap();
        let ClaimOutcome::Claimed(token) = fixture
            .store
            .claim_in(candidate, "fixture-member", now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("expected reservation claim");
        };
        assert!(matches!(
            fixture
                .store
                .finish_claim(
                    &token,
                    AttemptResult::Settled {
                        evidence_id: "unverified".into()
                    },
                    now
                )
                .await,
            Err(WriterError::Invalid(_))
        ));
        let mut foreign = observed.clone();
        foreign.request.runtime_generation += 1;
        let attempted = |observed| AttemptResult::ReservationSettled {
            finality: Box::new(HomeReservationFinality {
                evidence_id: effect.as_str().to_owned(),
                observed,
            }),
        };
        assert!(matches!(
            fixture
                .store
                .finish_claim(&token, attempted(foreign), now)
                .await,
            Err(WriterError::Invalid(_))
        ));
        for (_, invalid) in &malformed {
            assert!(matches!(
                fixture
                    .store
                    .finish_claim(&token, attempted(invalid.clone()), now)
                    .await,
                Err(WriterError::Invalid(_))
            ));
        }
        let settled_observation = if status == "failed" {
            initial
        } else {
            observed
        };
        assert_eq!(
            fixture
                .store
                .finish_claim(&token, attempted(settled_observation), now)
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
        if status == "retiring" {
            let groups = ExpectedDebtGroups {
                credential: no_effect(),
                channel: no_effect(),
                home: ExpectedDebtGroup::Debts {
                    debts: vec![debt(&origin, HOME)],
                },
            };
            seal_groups(&fixture, &origin, &groups, &[CREDENTIAL, CHANNEL]).await;
            let settled = fixture.row(&key).await;
            for (_, invalid) in malformed {
                fixture.rows().update_one(
                    doc! {"_id": &key},
                    doc! {"$set": {"settlement.reservation_finality.observed": mongodb::bson::serialize_to_document(&invalid).unwrap()}},
                ).await.unwrap();
                let mut session = fixture.tx().await;
                assert_eq!(
                    fixture
                        .store
                        .settled_for_fence(&mut session, &origin, &groups)
                        .await
                        .unwrap()
                        .unresolved,
                    [key.as_str()]
                );
                assert_eq!(
                    fixture
                        .store
                        .settled_for_owner(&mut session, &origin.owner_id)
                        .await
                        .unwrap()
                        .unresolved,
                    [key.as_str()]
                );
                session.abort_transaction().await.unwrap();
            }
            fixture
                .rows()
                .replace_one(doc! {"_id": &key}, settled)
                .await
                .unwrap();
            let mut session = fixture.tx().await;
            assert!(fixture
                .store
                .settled_for_fence(&mut session, &origin, &groups)
                .await
                .unwrap()
                .is_closed());
            session.abort_transaction().await.unwrap();
        }
    }
    let mut session = fixture.tx().await;
    assert!(fixture
        .store
        .settled_for_owner(&mut session, &SubjectId::new(FIXTURE_OWNER))
        .await
        .unwrap()
        .is_closed());
    session.abort_transaction().await.unwrap();
    fixture
        .rows()
        .update_one(
            doc! {"_id": &home_keys[0]},
            doc! {"$unset": {"settlement.reservation_finality": ""}},
        )
        .await
        .unwrap();
    let mut session = fixture.tx().await;
    assert_eq!(
        fixture
            .store
            .settled_for_owner(&mut session, &SubjectId::new(FIXTURE_OWNER))
            .await
            .unwrap()
            .unresolved,
        [home_keys[0].as_str()]
    );
    session.abort_transaction().await.unwrap();
    fixture.cleanup().await;
}
