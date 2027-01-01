use super::test_support::*;
use super::*;
use crate::profiles::store::{
    AgentProfileStore, InMemoryProfileStore, SandboxProfileStore, WorkspaceProfileStore,
};
use crate::profiles::{content_digest, AgentProvider, ProfileCapacityBounds};
use crate::sandbox::store::{AgentStore, SandboxStore, WorkspaceStore, WorktreeStore};
use crate::sandbox::*;
use crate::{Authorization, Caller, Capability, CoreError, SandboxId, ServiceId, SubjectId};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

mod inspection;
mod preparation;
mod readiness;
mod reset;
mod reset_eligibility;
mod retry;
mod tools;

#[tokio::test]
async fn binding_service_pins_profiles_without_catalogue_writes_and_replays_conversation_identity()
{
    let f = fixture();
    let binding = f.ready().await;
    let sandbox = f
        .store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert!(sandbox
        .credential
        .reaches
        .contains(&ServiceId::new("baseline")));
    assert!(f
        .profiles
        .sandbox_profile(&sandbox.profile.id)
        .await
        .unwrap()
        .is_none());
    let pinned = f.service.profiles.sandbox(&binding).unwrap();
    assert_eq!(sandbox.profile.id, pinned.profile_id);
    assert_eq!(sandbox.profile.content, pinned.content);
    assert_eq!(pinned.published_at, binding.created_at);
    assert_eq!(pinned.revision, 1);
    let workspace = f
        .store
        .get_workspace(&binding.workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert!(f
        .profiles
        .workspace_profile(&workspace.profile.id)
        .await
        .unwrap()
        .is_none());
    let pinned = f.service.profiles.workspace(&binding).unwrap();
    assert_eq!(workspace.profile.id, pinned.profile_id);
    assert_eq!(workspace.profile.content, pinned.content);
    assert_eq!(pinned.published_at, binding.created_at);
    assert_eq!(pinned.revision, 1);
    let replay = f.put("binding-one", "Original instruction").await;
    assert_eq!(replay, binding);
    let (a, b) = tokio::join!(
        f.service
            .ensure_conversation(&f.caller, "binding-one", "conversation_one"),
        f.service
            .ensure_conversation(&f.caller, "binding-one", "conversation_one")
    );
    let (a, created) = a.unwrap();
    let (b, other_created) = b.unwrap();
    assert_ne!(created, other_created);
    assert_eq!(a, b);
    f.service
        .reconcile_conversation(&binding, &a)
        .await
        .unwrap();
    f.service
        .reconcile_conversation(&binding, &a)
        .await
        .unwrap();
    let agent = f.store.get_agent(&a.agent_id).await.unwrap().unwrap();
    assert_eq!(agent.worktree_id, a.worktree_id);
    assert_eq!(agent.owner, binding.owner);
    assert!(f
        .profiles
        .agent_profile(&agent.profile.id)
        .await
        .unwrap()
        .is_none());
    let pinned = f.service.profiles.agent(&binding).unwrap();
    assert_eq!(agent.profile.id, pinned.profile_id);
    assert_eq!(agent.profile.content, pinned.content);
    assert_eq!(pinned.published_at, binding.created_at);
    assert_eq!(pinned.revision, 1);
    assert!(f
        .store
        .get_worktree(&a.worktree_id)
        .await
        .unwrap()
        .is_some());
    f.service
        .retire_conversation(&f.caller, "binding-one", "conversation_one")
        .await
        .unwrap();
    let retiring = f
        .store
        .binding_conversation("binding-one", 1, "conversation_one")
        .await
        .unwrap()
        .unwrap();
    f.service
        .reconcile_conversation(&binding, &retiring)
        .await
        .unwrap();
    let agent = f.store.get_agent(&a.agent_id).await.unwrap().unwrap();
    assert_eq!(
        agent.requested_stop_reason,
        Some(AgentStopReason::BindingRetired)
    );
    assert!(matches!(
        f.service
            .ensure_conversation(&f.caller, "binding-one", "conversation_one")
            .await,
        Err(BindingError::Conflict)
    ));
}

#[tokio::test]
async fn binding_rejects_invalid_credential_before_reserving_the_identifier() {
    let f = fixture();
    let value = profile("Instruction");
    let digest = format!("sha256:{}", content_digest(&value).unwrap());
    let key = ProvidedCredential::new("unsupported-format".into()).unwrap();
    assert!(matches!(
        f.service
            .put(&f.caller, "binding-one", value, &digest, &key)
            .await,
        Err(BindingError::InvalidRequest(_))
    ));
    assert!(f.store.binding("binding-one").await.unwrap().is_none());
    assert!(f.custody.keys.lock().unwrap().is_empty());
}

#[tokio::test]
async fn binding_rejects_missing_environment_before_reserving_or_retaining_credentials() {
    let f = fixture();
    for remove in [true, false] {
        let mut value = profile("Instruction");
        if remove {
            value.as_object_mut().unwrap().remove("environment");
        } else {
            value["environment"] = serde_json::Value::Null;
        }
        let digest = format!("sha256:{}", content_digest(&value).unwrap());
        assert!(matches!(
            f.service
                .put(&f.caller, "binding-one", value, &digest, &f.key)
                .await,
            Err(BindingError::InvalidRequest(_))
        ));
        assert!(f.store.binding("binding-one").await.unwrap().is_none());
        assert!(f.custody.keys.lock().unwrap().is_empty());
        assert!(f.custody.values.lock().unwrap().is_empty());
    }
    let binding = f.ready().await;
    assert_eq!(binding.state, BindingState::Ready);
}

mod access;
mod rotation;

mod resource_access;

mod command_tests;

mod existing;

mod continuity;

mod retirement;
