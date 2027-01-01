use crate::store::outbox_debts::DebtOriginExt as _;
use super::*;

fn preemption_parent(parent: &mut Sandbox, status: SandboxStatus) {
    use layer2_core::sandbox::TypedFailure;
    use SandboxStatus::*;

    let at = parent.created_at.clone();
    let at_ms = i64::try_from(seconds_from_rfc3339(&at).unwrap()).unwrap() * 1_000;
    match status {
        Pausing | Paused | Reviving | Rotating => {
            let (home, binding) =
                crate::store::MongoSandboxStore::native_retained_home_and_runtime_fixture(
                    parent.id.as_str(),
                );
            seed_retained_retirement_predecessor_with_native_pair(
                parent, status, MEMBER, at_ms, home, binding,
            );
        }
        Failed => {
            parent
                .transition(
                    Failed,
                    at,
                    Some(TypedFailure {
                        class: "provisioning_failed".into(),
                        detail: "Sandbox creation was interrupted during the lifecycle cutover."
                            .into(),
                    }),
                )
                .unwrap();
            parent.work.next_fence = 2;
        }
        Provisioning | Active => {
            let lease =
                retirement_fixture_lease(parent, MajorOpKind::ProvisionSandbox, MEMBER, at_ms);
            parent.hydrate_operation_lease(Some(lease));
            parent.status = status;
            if status == Active {
                settle_fixture_sandbox_work(at, parent);
            }
        }
        other => panic!("unexpected predecessor {other:?}"),
    }
    parent.revision = 1;
}

pub(super) async fn exercise_retirement_preemption(payable: bool) {
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;

    let (database, store) = mongo().await;
    let fixture = Fixture::new().await;
    let original = fixture.harness.create().await;
    let parents = database.collection::<Document>("sandboxes");
    for (index, status) in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Failed,
    ]
    .into_iter()
    .enumerate()
    {
        let mut parent = original.clone();
        parent.id = SandboxId(format!("sbx_retire_{}", status.as_str()));
        parent.name = format!("retire-{}", status.as_str());
        if payable {
            parent.lifecycle.home = Some(confirmed_home(&parent.id, "fixture-preempt-home"));
            parent.lifecycle.runtime_generation_high_water = 1;
        }
        preemption_parent(&mut parent, status);
        let predecessor = parent.operation_lease().cloned();
        let owns_home = parent.lifecycle.home.is_some();
        if status == SandboxStatus::Failed {
            parent.hydrate_owner_slot_released(true);
        }
        store.create_sandbox(parent.clone()).await.unwrap();
        let channel = if payable {
            seed_prepared_mint(
                &database,
                &parent,
                "mint_00000000-0000-4000-8000-000000000023",
            )
            .await;
            Some(seed_removed_workspace_channel(&database, &store, &parent).await)
        } else {
            None
        };
        let prior_release = (status == SandboxStatus::Failed).then(|| {
            doc! { "op_id": null, "op_fence": 1_i64 }
        });
        let mut projection = doc! {
            "shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str())),
        };
        if let Some(lease) = &predecessor {
            projection.insert(
                "op_lease",
                mongodb::bson::serialize_to_document(lease).unwrap(),
            );
        }
        if let Some(rollback_image) = &parent.lifecycle.rollback_image {
            projection.insert("rollback_image", rollback_image.as_str());
        }
        if let Some(origin) = &prior_release {
            projection.insert("owner_slot_released", true);
            projection.insert("owner_slot_release_origin", origin.clone());
        }
        parents
            .update_one(
                doc! { "_id": parent.id.as_str() },
                doc! { "$set": projection },
            )
            .await
            .unwrap();
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap(),
            Some(parent.clone())
        );
        let request = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "test-owner-retire",
            member: MEMBER,
            now_ms: NOW,
        };
        let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap()
        else {
            panic!("expected fresh seal for {status:?}");
        };
        assert_eq!(
            receipt.op_fence,
            predecessor.map_or(1, |lease| lease.op_fence + 1)
        );
        let retired = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert_eq!(
            retired.status,
            layer2_core::sandbox::SandboxStatus::Retiring
        );
        let committed = retirement_snapshot(&database, &parent).await;
        let sealed = &committed.parent;
        assert!(sealed.get_bool("owner_slot_released").unwrap());
        assert!(!sealed.get_bool("work_pending").unwrap());
        let expected_original_release = prior_release.unwrap_or_else(|| {
            doc! {
                "op_id": &receipt.op_id,
                "op_fence": i64::try_from(receipt.op_fence).unwrap(),
            }
        });
        assert_eq!(
            sealed.get_document("owner_slot_release_origin").unwrap(),
            &expected_original_release,
        );
        let quota_after = committed.quota.as_ref().unwrap();
        assert_eq!(
            quota_after.get_i64("fence").unwrap(),
            i64::try_from(index).unwrap() + 1
        );
        let keys = DeterministicKeyTree::new(parent.id.as_str(), request.op_id, receipt.op_fence);
        if let Some(channel) = channel {
            let groups: crate::store::outbox_debts::ExpectedDebtGroups =
                mongodb::bson::deserialize_from_document(
                    sealed
                        .get_document("retirement_expected_debt_groups")
                        .unwrap()
                        .clone(),
                )
                .unwrap();
            use crate::store::outbox_debts::{DebtRef, ExpectedDebtGroup};
            assert_eq!(committed.debts.len(), 3);
            for (kind, group, inherited) in [
                (
                    CompensationDebtKind::CredentialRevoke,
                    groups.credential,
                    None,
                ),
                (
                    CompensationDebtKind::ChannelUnbind,
                    groups.channel,
                    Some(&channel),
                ),
                (CompensationDebtKind::HomeStorageRelease, groups.home, None),
            ] {
                let key = inherited
                    .map_or_else(|| keys.compensation_debt_key(kind), |debt| debt.key.clone());
                let fence = inherited.map_or(receipt.op_fence, |debt| debt.origin_fence);
                assert_eq!(
                    group,
                    ExpectedDebtGroup::Debts {
                        debts: vec![DebtRef {
                            key: key.clone(),
                            kind,
                            origin_fence: fence
                        }],
                    }
                );
                let row = committed
                    .debts
                    .iter()
                    .find(|row| row.get_str("_id").unwrap() == key)
                    .unwrap();
                assert_eq!(row.get_str("kind").unwrap(), kind.as_str());
                assert_eq!(row.get_str("status").unwrap(), "pending");
                assert_eq!(
                    row.get_i64("op_fence").unwrap(),
                    i64::try_from(fence).unwrap()
                );
            }
            assert!(sealed
                .get_array("retirement_no_effect_proofs")
                .unwrap()
                .is_empty());
        } else {
            assert_eq!(committed.debts.len(), usize::from(owns_home));
            let proofs = sealed.get_array("retirement_no_effect_proofs").unwrap();
            assert_eq!(proofs.len(), 3 - usize::from(owns_home));
            let groups = sealed
                .get_document("retirement_expected_debt_groups")
                .unwrap();
            for (kind, group) in [
                (CompensationDebtKind::CredentialRevoke, "credential"),
                (CompensationDebtKind::ChannelUnbind, "channel"),
                (CompensationDebtKind::HomeStorageRelease, "home"),
            ] {
                if owns_home && kind == CompensationDebtKind::HomeStorageRelease {
                    let debt = &committed.debts[0];
                    assert_eq!(debt.get_str("kind").unwrap(), kind.as_str());
                    assert_eq!(
                        debt.get_str("_id").unwrap(),
                        keys.compensation_debt_key(kind).as_str()
                    );
                    assert_eq!(
                        debt.get_i64("op_fence").unwrap(),
                        i64::try_from(receipt.op_fence).unwrap()
                    );
                    assert_eq!(
                        groups
                            .get_document(group)
                            .unwrap()
                            .get_str("disposition")
                            .unwrap(),
                        "debts"
                    );
                    continue;
                }
                let expected =
                    keys.compensation_effect_key(kind, "no_effect", parent.owner.as_str());
                let saved = groups.get_document(group).unwrap();
                assert_eq!(saved.get_str("disposition").unwrap(), "no_effect");
                assert_eq!(saved.get_str("evidence_id").unwrap(), expected.as_str());
                assert!(proofs.iter().any(|proof| {
                    let row = proof.as_document().unwrap();
                    row.get_str("kind").ok() == Some(kind.as_str())
                        && row.get_str("evidence_id").ok() == Some(expected.as_str())
                        && row.get_str("owner_id").ok() == Some(parent.owner.as_str())
                        && row.get_str("sandbox_id").ok() == Some(parent.id.as_str())
                        && row.get_str("op_id").ok() == Some(request.op_id)
                        && row.get_i64("origin_fence").ok()
                            == Some(i64::try_from(receipt.op_fence).unwrap())
                }));
            }
        }
        assert_eq!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Replayed(receipt)
        );
        assert_eq!(retirement_snapshot(&database, &parent).await, committed);
    }
    database.drop().await.unwrap();
}

async fn seed_removed_workspace_channel(
    database: &mongodb::Database,
    store: &crate::store::MongoSandboxStore,
    parent: &Sandbox,
) -> crate::store::outbox_debts::DebtRef {
    use crate::store::outbox_debts::{
        DebtRef, DebtResource, DebtWriter, InsertOutcome, Origin, PendingIntent, UnbindTarget,
    };
    use layer2_core::sandbox::{store::WorkspaceStore as _, WorkspaceStatus};

    let at = start_time(parent);
    let agent = lifecycle_queue_tests::ready_agent(parent, at);
    let mut workspace = lifecycle_recovery_tests::workspace_for(&agent, at);
    workspace.status = WorkspaceStatus::Removed;
    workspace.removed_at = Some(rfc3339_at(at));
    store.create_workspace(workspace.clone()).await.unwrap();
    let lease = ActiveOpLease::successor(
        None,
        "fixture-remove-workspace".into(),
        MajorOpKind::RemoveWorkspace,
        MEMBER.into(),
        NOW - 1,
    )
    .unwrap();
    let origin = Origin {
        resource: DebtResource::Workspace(workspace.id.clone()),
        sandbox_id: parent.id.clone(),
        owner_id: parent.owner.clone(),
        op_id: lease.op_id.clone(),
        op_fence: lease.op_fence,
        write_fence: lease.op_fence,
    };
    let mut session = database.client().start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let update = database
        .collection::<Document>("workspaces")
        .update_one(
            doc! { "_id": workspace.id.as_str() },
            doc! { "$set": { "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap() } },
        )
        .session(&mut session)
        .await
        .unwrap();
    assert_eq!(update.matched_count, 1);
    let results = store
        .outbox_debts()
        .upsert_pending(
            &mut session,
            &origin,
            &[PendingIntent::ChannelUnbind(vec![UnbindTarget {
                channel_id: "fixture-channel".into(),
                connection_ref: "fixture-connection".into(),
                binding_id: "fixture-binding".into(),
                version: 1,
            }])],
            NOW,
        )
        .await
        .unwrap();
    assert_eq!(results, [InsertOutcome::Inserted]);
    session.commit_transaction().await.unwrap();
    let kind = CompensationDebtKind::ChannelUnbind;
    DebtRef {
        key: origin.debt_key(kind),
        kind,
        origin_fence: origin.op_fence,
    }
}
