use super::super::MongoSandboxStore;
use layer2_core::profiles::store::AgentProfileStore as _;
use layer2_core::profiles::{
    private_agent_profile_id, AgentProfile, AgentProfileContent, AgentProfileSnapshot,
    ProfileVisibility,
};
use layer2_core::SubjectId;

pub(in crate::store::native_prepared) async fn seed(
    store: &MongoSandboxStore,
    owner: &SubjectId,
    operation_key: &str,
    name: &str,
    content: &AgentProfileContent,
) -> AgentProfileSnapshot {
    let profiles = crate::store::sandbox_mongo::MongoProfileStore::open(
        &store.client,
        &store.sandboxes.namespace().db,
    )
    .await
    .unwrap();
    let key = crate::agent_lifecycle::inline_profile_key(operation_key, "agent");
    let id = private_agent_profile_id(owner, &key).unwrap();
    let now = layer2_core::now_rfc3339();
    let draft = AgentProfile {
        id,
        owner: owner.clone(),
        internal: true,
        name: name.into(),
        description: "Inline Agent Manager configuration".into(),
        visibility: ProfileVisibility::Private,
        forked_from: None,
        uses_count: 0,
        draft: content.clone(),
        draft_version: 1,
        created_at: now.clone(),
        updated_at: now.clone(),
        retired_at: None,
    };
    profiles.create_agent_profile(draft.clone()).await.unwrap();
    let revision = profiles
        .ensure_initial_agent_profile(&draft, now)
        .await
        .unwrap();
    AgentProfileSnapshot::from(&revision)
}
