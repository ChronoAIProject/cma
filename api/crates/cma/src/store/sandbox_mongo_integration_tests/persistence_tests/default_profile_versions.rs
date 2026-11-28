use super::*;
use crate::store::{
    default_profiles::DefaultProfileVersion::{V2, V3},
    settings::MongoPlatformSettingsStore,
};
use layer2_core::{
    profiles::{
        AgentProfileRef, ProfileAdminStore, ProfileCapacityBounds, ProfileLocator,
        ProfileStoreError,
    },
    PlatformDefaults, PlatformSettingsStore, StoreError,
};

async fn legacy_rows(store: &MongoProfileStore) -> Vec<Document> {
    let mut rows = Vec::new();
    for (collection, id) in [
        (&store.agent_profiles, "agp_default_v2"),
        (&store.agent_revisions, "agp_default_v2:0000000001"),
        (&store.workspace_profiles, "wkp_default_v2"),
        (&store.workspace_revisions, "wkp_default_v2:0000000001"),
        (&store.sandbox_profiles, "sbp_default_v2"),
        (&store.sandbox_revisions, "sbp_default_v2:0000000001"),
    ] {
        rows.push(
            collection
                .find_one(doc! {"_id": id})
                .await
                .unwrap()
                .unwrap(),
        );
    }
    rows
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn legacy_default_profiles_restart_and_candidate_switch_use_one_settings_revision() {
    let (client, name) = database("default_profile_versions").await;
    let store = MongoProfileStore::open(&client, &name).await.unwrap();
    let settings = MongoPlatformSettingsStore::open(&client, &name)
        .await
        .unwrap();
    let bounds = ProfileCapacityBounds {
        min_cpu_millis: 100,
        max_cpu_millis: 8_000,
        min_memory_mib: 128,
        max_memory_mib: 16_384,
    };
    let legacy = DefaultProfileSpec {
        cpu_millis: 1_000,
        memory_mib: 1_024,
        agent_model: "gpt-6".into(),
        agent_effort: ThinkingEffort::High,
    };

    let empty = settings.read_for_startup().await.unwrap().unwrap();
    assert_eq!(empty.revision, 0);
    assert_eq!(empty.settings.defaults, V2.defaults());
    store
        .seed_default_profiles(&legacy, bounds, &[])
        .await
        .unwrap();
    store
        .agent_profiles
        .update_one(
            doc! {"_id": "agp_default_v2"},
            doc! {"$set": {"uses_count": 7_i64, "record.uses_count": 7_i64}},
        )
        .await
        .unwrap();
    let mut saved = empty.settings;
    saved.limits.max_sandboxes_per_user = 12;
    let saved = settings.replace(0, &saved).await.unwrap();
    let before = legacy_rows(&store).await;

    let restarted = MongoProfileStore::open(&client, &name).await.unwrap();
    let read = settings.read_for_startup().await.unwrap().unwrap();
    assert_eq!(read, saved);
    restarted
        .prepare_default_profiles(&read.settings.defaults, &legacy, bounds, &[])
        .await
        .unwrap();
    assert_eq!(legacy_rows(&restarted).await, before);
    assert_eq!(
        restarted
            .agent_profiles
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );

    let mut candidate = saved.settings.clone();
    candidate.defaults = V3.defaults();
    assert!(matches!(
        settings.replace(saved.revision, &candidate).await,
        Err(StoreError::ReferenceUnavailable(_))
    ));
    let writer = MongoPlatformSettingsStore::open(&client, &name)
        .await
        .unwrap()
        .with_candidate_defaults_writes();
    assert!(matches!(
        writer.replace(saved.revision, &candidate).await,
        Err(StoreError::ReferenceUnavailable(_))
    ));
    assert_eq!(settings.read().await.unwrap(), saved);

    for _ in 0..2 {
        restarted
            .publish_default_profiles(V3, &legacy, bounds, &[])
            .await
            .unwrap();
    }
    assert_eq!(settings.read().await.unwrap(), saved);
    assert!(matches!(
        settings.replace(saved.revision, &candidate).await,
        Err(StoreError::ReferenceUnavailable(_))
    ));
    let revision = restarted
        .agent_revisions
        .find_one(doc! {
            "_id": "agp_default_v3:0000000001"
        })
        .await
        .unwrap()
        .unwrap();
    let revision = crate::store::agent_profiles::read_revision(&revision).unwrap();
    assert_eq!(revision.content.model.as_deref(), Some("gpt-6.2-sol"));
    assert_eq!(revision.content.thinking_effort, ThinkingEffort::High);
    assert!(matches!(
        restarted
            .retire_profile(
                &ProfileLocator::Agent(candidate.defaults.agent_profile.id.clone()),
                NOW.into()
            )
            .await,
        Err(ProfileStoreError::Protected)
    ));

    for invalid in [
        PlatformDefaults {
            workspace_profile: V2.defaults().workspace_profile,
            ..V3.defaults()
        },
        PlatformDefaults {
            agent_profile: AgentProfileRef::new(V3.defaults().agent_profile.id, 2),
            ..V3.defaults()
        },
    ] {
        let mut partial = candidate.clone();
        partial.defaults = invalid;
        assert!(matches!(
            writer.replace(saved.revision, &partial).await,
            Err(StoreError::ReferenceUnavailable(_))
        ));
    }
    let missing = doc! {"_id": "wkp_default_v3:0000000001"};
    restarted
        .workspace_revisions
        .delete_one(missing.clone())
        .await
        .unwrap();
    assert!(matches!(
        writer.replace(saved.revision, &candidate).await,
        Err(StoreError::ReferenceUnavailable(_))
    ));
    assert!(matches!(
        restarted
            .prepare_default_profiles(&candidate.defaults, &legacy, bounds, &[])
            .await,
        Err(StoreError::Malformed(_))
    ));
    assert!(restarted
        .workspace_revisions
        .find_one(missing)
        .await
        .unwrap()
        .is_none());
    assert_eq!(settings.read().await.unwrap(), saved);
    restarted
        .publish_default_profiles(V3, &legacy, bounds, &[])
        .await
        .unwrap();

    let active = writer
        .replace_with_changes(saved.revision, &candidate, &Default::default())
        .await
        .unwrap();
    assert_eq!(active.revision, saved.revision + 1);
    assert_eq!(active.settings, candidate);
    let read = settings.read_for_startup().await.unwrap().unwrap();
    assert_eq!(read, active);
    restarted
        .prepare_default_profiles(&read.settings.defaults, &legacy, bounds, &[])
        .await
        .unwrap();
    assert!(matches!(
        settings.replace(saved.revision, &saved.settings).await,
        Err(StoreError::RevisionConflict { actual, .. }) if actual == active.revision
    ));
    let rolled_back = settings
        .replace(active.revision, &saved.settings)
        .await
        .unwrap();
    assert_eq!(rolled_back.revision, active.revision + 1);
    assert_eq!(rolled_back.settings, saved.settings);
    restarted
        .prepare_default_profiles(&rolled_back.settings.defaults, &legacy, bounds, &[])
        .await
        .unwrap();
    assert_eq!(legacy_rows(&restarted).await, before);
    assert_eq!(
        restarted
            .agent_revisions
            .count_documents(doc! {})
            .await
            .unwrap(),
        2
    );
    client.database(&name).drop().await.unwrap();
}
