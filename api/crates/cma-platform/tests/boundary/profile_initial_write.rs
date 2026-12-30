use cma_platform::profiles::{
    AgentProfile, AgentProfileStore, InMemoryProfileStore, ProfileStoreError, ProfileVisibility,
};
use cma_platform::rules::{require_initial_profile_write, InitialProfileWrite};

#[test]
fn initial_profile_writes_refuse_invalid_draft_and_publication_state() {
    use InitialProfileWrite::{CreateDraft, Publish};
    let conflict = Err(ProfileStoreError::Conflict);
    assert_eq!(
        require_initial_profile_write(1, false, CreateDraft, ProfileStoreError::Conflict),
        Ok(())
    );
    let private = Publish {
        retired: false,
        visibility: "private",
    };
    assert_eq!(
        require_initial_profile_write(1, false, private, ProfileStoreError::Conflict),
        Ok(())
    );
    for (version, forked, write) in [
        (0, false, CreateDraft),
        (2, false, CreateDraft),
        (u64::MAX, false, private),
        (1, true, CreateDraft),
        (1, true, private),
        (2, false, private),
        (
            1,
            false,
            Publish {
                retired: false,
                visibility: "public",
            },
        ),
        (
            1,
            false,
            Publish {
                retired: true,
                visibility: "private",
            },
        ),
        (
            1,
            false,
            Publish {
                retired: false,
                visibility: "",
            },
        ),
    ] {
        assert_eq!(
            require_initial_profile_write(version, forked, write, ProfileStoreError::Conflict),
            conflict
        );
    }
}

#[tokio::test]
async fn in_memory_initial_publication_preserves_the_ordinary_create_and_replay_contract() {
    let store = InMemoryProfileStore::default();
    let first: AgentProfile = serde_json::from_value(serde_json::json!({
        "id": "agp_initial_gate",
        "owner": "publisher",
        "name": "Research",
        "description": "",
        "visibility": "private",
        "draft": {"thinking_effort": "high", "permission_level": "guarded"},
        "draft_version": 1,
        "created_at": "2026-01-02T03:04:05Z",
        "updated_at": "2026-01-02T03:04:05Z"
    }))
    .unwrap();
    let mut later = first.clone();
    later.id = cma_types::AgentProfileId("agp_later_draft".into());
    later.draft_version = 2;
    store.create_agent_profile(later.clone()).await.unwrap();
    assert_eq!(
        store
            .ensure_initial_agent_profile(&later, "2026-01-03T03:04:05Z".into())
            .await,
        Err(ProfileStoreError::Conflict)
    );
    assert_eq!(
        store.agent_profile_revision(&later.id, 1).await.unwrap(),
        None
    );

    store.create_agent_profile(first.clone()).await.unwrap();
    let mut public = first.clone();
    public.visibility = ProfileVisibility::Public;
    let mut retired = first.clone();
    retired.retired_at = Some("2026-01-03T03:04:05Z".into());
    for rejected in [public, retired] {
        assert_eq!(
            store
                .ensure_initial_agent_profile(&rejected, "2026-01-03T03:04:05Z".into())
                .await,
            Err(ProfileStoreError::Conflict)
        );
    }
    assert_eq!(
        store.agent_profile_revision(&first.id, 1).await.unwrap(),
        None
    );
    let revision = store
        .ensure_initial_agent_profile(&first, "2026-01-03T03:04:05Z".into())
        .await
        .unwrap();
    assert_eq!(revision.revision, 1);
    assert_eq!(
        store
            .ensure_initial_agent_profile(&first, "2026-01-04T03:04:05Z".into())
            .await,
        Ok(revision)
    );
    assert_eq!(
        store.agent_profile_revision(&first.id, 2).await.unwrap(),
        None
    );
}
