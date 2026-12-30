use super::*;
use layer2_core::profiles::PublicValueTestScanner;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn startup_document_containment_leaves_unsupported_versions_to_readers_and_audit() {
    let (client, name) = database("unknown_version").await;
    let db = client.database(&name);
    let id = SandboxId("future".into());
    db.collection::<Document>(SANDBOXES)
        .insert_one(doc! { "_id": id.as_str(), "document_schema_version": 2_i64 })
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert!(matches!(
        store.get_sandbox(&id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(matches!(
        crate::store::schema::refuse_unknown_versions(&db, &[SANDBOXES]).await,
        Err(layer2_core::StoreError::Malformed(_))
    ));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn startup_document_containment_holds_profile_metadata_without_repairing_it() {
    use layer2_core::{
        profiles::{MarketplaceError, MarketplaceLocator, MarketplaceQuery, MarketplaceStore},
        AgentProfileId, DEFAULT_AGENT_PROFILE_ID, DEFAULT_PROFILE_REVISION,
        DEFAULT_WORKSPACE_PROFILE_ID,
    };
    let (client, name) = database("default_profile_metadata").await;
    let mut store = MongoProfileStore::open(&client, &name).await.unwrap();
    let bounds = layer2_core::profiles::ProfileCapacityBounds {
        min_cpu_millis: 100,
        max_cpu_millis: 8_000,
        min_memory_mib: 128,
        max_memory_mib: 16_384,
    };
    let spec = DefaultProfileSpec {
        cpu_millis: 1_000,
        memory_mib: 1_024,
        agent_model: "model-a".into(),
        agent_effort: ThinkingEffort::High,
    };
    store
        .seed_default_profiles(&spec, bounds, &PublicValueTestScanner([]))
        .await
        .unwrap();
    let key = doc! {"_id":DEFAULT_AGENT_PROFILE_ID};
    let revision_key =
        doc! {"_id":format!("{DEFAULT_AGENT_PROFILE_ID}:{DEFAULT_PROFILE_REVISION:010}")};
    store
        .agent_profiles
        .update_one(key.clone(), doc! {"$set":{"last_revision":99_i64}})
        .await
        .unwrap();
    store
        .agent_revisions
        .update_one(revision_key.clone(), doc! {"$set":{"profile_id":false}})
        .await
        .unwrap();
    let draft = store.agent_profiles.find_one(key.clone()).await.unwrap();
    let revision = store
        .agent_revisions
        .find_one(revision_key.clone())
        .await
        .unwrap();
    assert!(store
        .seed_default_profiles(&spec, bounds, &PublicValueTestScanner([]))
        .await
        .is_err());
    store.startup_document_containment = true;
    store
        .seed_default_profiles(&spec, bounds, &PublicValueTestScanner([]))
        .await
        .unwrap();
    let locator = MarketplaceLocator::Agent(AgentProfileId(DEFAULT_AGENT_PROFILE_ID.into()));
    for invalid_revision in [99_i64, i64::MAX] {
        store
            .agent_profiles
            .update_one(
                key.clone(),
                doc! {"$set":{"last_revision": invalid_revision}},
            )
            .await
            .unwrap();
        store
            .seed_default_profiles(&spec, bounds, &PublicValueTestScanner([]))
            .await
            .unwrap();
        let page = store
            .list_marketplace(&MarketplaceQuery::default())
            .await
            .unwrap();
        assert!(!page
            .items
            .iter()
            .any(|item| item.id == DEFAULT_AGENT_PROFILE_ID));
        assert!(page
            .items
            .iter()
            .any(|item| item.id == DEFAULT_WORKSPACE_PROFILE_ID));
        assert!(matches!(
            store.read_marketplace(&locator).await,
            Err(MarketplaceError::NotFound)
        ));
    }
    store
        .agent_profiles
        .update_one(key.clone(), doc! {"$set":{"last_revision": 99_i64}})
        .await
        .unwrap();
    assert_eq!(store.agent_profiles.find_one(key).await.unwrap(), draft);
    assert_eq!(
        store.agent_revisions.find_one(revision_key).await.unwrap(),
        revision
    );
    let changed = DefaultProfileSpec {
        agent_model: "changed".into(),
        ..spec
    };
    assert!(store
        .seed_default_profiles(&changed, bounds, &PublicValueTestScanner([]))
        .await
        .is_err());
    client.database(&name).drop().await.unwrap();
}
