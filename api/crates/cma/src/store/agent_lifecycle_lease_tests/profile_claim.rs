use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn agent_profile_draft_and_initial_revision_require_the_current_claim() {
    use layer2_core::profiles::{
        store::AgentProfileStore, AgentProfile, AgentProfileContent, PermissionLevel,
        ProfileStoreError, ProfileVisibility, ThinkingEffort,
    };
    use layer2_core::AgentProfileId;

    let (f, stale, candidate) = active_takeover_fixture().await;
    let owner = SubjectId::new("owner");
    let profiles = crate::store::MongoProfileStore::open(f.db.client(), f.db.name())
        .await
        .unwrap();
    let old_profiles = profiles.for_lifecycle(&owner, &stale);
    let now = now_rfc3339();
    let draft = AgentProfile {
        internal: true,
        id: AgentProfileId::generate(),
        owner: owner.clone(),
        name: "Lifecycle profile fixture".into(),
        description: String::new(),
        visibility: ProfileVisibility::Private,
        forked_from: None,
        uses_count: 0,
        draft: AgentProfileContent {
            isolated_agent: false,
            model: None,
            thinking_effort: ThinkingEffort::High,
            permission_level: PermissionLevel::Guarded,
            skills: Vec::new(),
            system_prompt: "Fixture instruction".into(),
        },
        draft_version: 1,
        created_at: now.clone(),
        updated_at: now.clone(),
        retired_at: None,
    };
    old_profiles
        .create_agent_profile(draft.clone())
        .await
        .unwrap();
    let next = f
        .second
        .take_over_verified_lifecycle(&candidate, SUCCESSOR)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();

    let never_written = AgentProfile {
        id: AgentProfileId::generate(),
        ..draft.clone()
    };
    assert!(matches!(
        old_profiles
            .create_agent_profile(never_written.clone())
            .await,
        Err(ProfileStoreError::Unavailable(_))
    ));
    assert!(profiles
        .agent_profile(&never_written.id)
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        old_profiles
            .ensure_initial_agent_profile(&draft, now.clone())
            .await,
        Err(ProfileStoreError::Unavailable(_))
    ));
    assert!(profiles
        .agent_profile_revision(&draft.id, 1)
        .await
        .unwrap()
        .is_none());

    let current = profiles.for_lifecycle(&owner, &next);
    current
        .create_agent_profile(never_written.clone())
        .await
        .unwrap();
    let published = current
        .ensure_initial_agent_profile(&draft, now)
        .await
        .unwrap();
    assert_eq!(published.revision, 1);
    assert_eq!(published.content, draft.draft);
    assert!(profiles
        .agent_profile(&never_written.id)
        .await
        .unwrap()
        .is_some());
    f.db.drop().await.unwrap();
}
