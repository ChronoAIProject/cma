use super::*;
use layer2_core::resource_access::{ResourceOwner, ResourcePolicyRecord};

#[derive(Clone, Copy, Debug)]
enum FenceChange {
    Owner,
    Parent,
    Policy,
    AuthorityExpiry,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn queued_cancellation_retry_rejects_changed_fences_after_abort() {
    for change in [
        FenceChange::Owner,
        FenceChange::Parent,
        FenceChange::Policy,
        FenceChange::AuthorityExpiry,
    ] {
        let (admin, _, name, app) = failpoint_fixture().await;
        let (store, agent, parent) = fixture(&name, &admin).await;
        super::super::super::budget_tests::configure_metered(&store, &agent.owner).await;
        let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
        let source = record(
            store
                .reserve_command(live_request(&agent, &parent, "budgeted-queued"))
                .await
                .unwrap(),
        );
        let request = cancellation(&agent, &parent, &source, "failed-retry");
        let budget_id = format!("command:{}", request.target.source_command_id.as_str());
        let ledger = ledger_snapshot(&store).await;
        assert!(
            ledger[2]
                .iter()
                .any(|row| row.get_str("_id").is_ok_and(|id| id == budget_id)),
            "the fixture requires a source-command budget reservation"
        );
        assert!(ledger[3].is_empty());
        let (agent, parent, store_ref) = (&agent, &parent, &store);
        let (result, concurrent) = cancel_across_abort(
            &admin,
            &name,
            &app,
            request,
            matches!(change, FenceChange::AuthorityExpiry),
            |deadline| async move {
                change.apply(store_ref, agent, parent, deadline).await;
                resource_snapshot(store_ref).await
            },
        )
        .await;
        let expected = match change {
            FenceChange::Owner => CommandLedgerError::NotFound,
            _ => CommandLedgerError::Conflict,
        };
        assert_eq!(result, Err(expected), "{change:?}");
        assert_eq!(ledger_snapshot(&store).await, ledger, "{change:?}");
        assert_eq!(resource_snapshot(&store).await, concurrent, "{change:?}");
        admin.database(&name).drop().await.unwrap();
    }
}

impl FenceChange {
    async fn apply(
        self,
        store: &MongoSandboxStore,
        agent: &Agent,
        parent: &Sandbox,
        deadline: Option<Instant>,
    ) {
        match self {
            Self::Owner => {
                for (collection, id) in [
                    (&store.agents, agent.id.as_str()),
                    (&store.sandboxes, parent.id.as_str()),
                ] {
                    let changed = collection
                        .update_one(
                            doc! {"_id": id},
                            doc! {
                                "$set": {"owner": "next-owner", "record.owner": "next-owner"},
                                "$inc": {"revision": 1_i64, "record.revision": 1_i64},
                            },
                        )
                        .await
                        .unwrap();
                    assert_eq!(changed.modified_count, 1);
                }
            }
            Self::Parent => {
                let changed = store
                    .sandboxes
                    .update_one(
                        doc! {"_id": parent.id.as_str()},
                        doc! {
                            "$inc": {"revision": 1_i64, "record.revision": 1_i64},
                        },
                    )
                    .await
                    .unwrap();
                assert_eq!(changed.modified_count, 1);
            }
            Self::Policy => {
                let policy = ResourcePolicyRecord {
                    sandbox_id: parent.id.clone(),
                    sandbox_created_at: parent.created_at.clone(),
                    owner: ResourceOwner::Person {
                        subject: parent.owner.clone(),
                    },
                    revision: 1,
                    organization_evidence: None,
                };
                store.resource_policies.insert_one(doc! {
                    "_id": parent.id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "owner_kind": "person", "owner_subject": parent.owner.as_str(), "revision": 1_i64,
                    "record": crate::store::sandbox_mongo::record_bson(&policy).unwrap(),
                }).await.unwrap();
            }
            Self::AuthorityExpiry => tokio::time::sleep_until(deadline.unwrap()).await,
        }
    }
}

async fn resource_snapshot(store: &MongoSandboxStore) -> Vec<Vec<Document>> {
    snapshot([&store.agents, &store.sandboxes, &store.resource_policies]).await
}
