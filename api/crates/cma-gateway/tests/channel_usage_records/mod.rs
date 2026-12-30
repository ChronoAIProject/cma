use cma_gateway::channel_usage_records::{
    channel_commit_selector, event_document, history_documents, read_event, read_state,
    require_channel_commit_state, retained_usage_state, state_document,
};
use layer2_core::{
    resource_access::{ResourceActor, ResourceOwner, ResourcePolicyFence},
    sandbox::{
        channel_usage::{
            plan_retained_channel_detachment, ActiveChannelBinding, AgentChannelUsageState,
            ChannelBindingChangeReason, ChannelBindingReference, ChannelUsageChange,
            ChannelUsageEvent, ChannelUsageMutation, StoredAgentChannelUsage,
        },
        store::{PageRequest, SandboxStoreError},
        AgentCreationOrigin, AgentCreationProvenance, AgentOrigin,
    },
    AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use mongodb::bson::{self, doc, Bson, Document};
use serde::de::DeserializeOwned;

const AT: &str = "2026-09-05T00:01:00Z";

fn attach() -> ChannelUsageEvent {
    let owner = SubjectId::new("fixture-owner");
    let creation = AgentCreationProvenance {
        schema_version: 1,
        agent_id: AgentId("agent-one".into()),
        agent_created_at: AT.into(),
        sandbox_id: SandboxId("sandbox-one".into()),
        sandbox_created_at: AT.into(),
        workspace_id: WorkspaceId("workspace-one".into()),
        worktree_id: WorktreeId("worktree-one".into()),
        owner: ResourceOwner::Person {
            subject: owner.clone(),
        },
        creation_origin: AgentCreationOrigin::Manual,
        created_by: None,
        provisioning_origin: AgentOrigin::Manual,
        creation_fingerprint: "f".repeat(64),
    };
    let binding = ChannelBindingReference {
        binding_id: "binding-one".into(),
        bridge_id: "bridge-one".into(),
        partition_id: "partition-one".into(),
        generation: 1,
        previous_binding_id: None,
    };
    let mutation = ChannelUsageMutation {
        policy_fence: ResourcePolicyFence {
            sandbox_id: creation.sandbox_id.clone(),
            sandbox_created_at: creation.sandbox_created_at.clone(),
            policy_revision: 0,
        },
        creation: creation.clone(),
        expected_revision: 0,
        key_sha256: "a".repeat(64),
        actor: ResourceActor::Human { subject: owner },
        change: ChannelUsageChange::Attach {
            binding: binding.clone(),
        },
        reason: ChannelBindingChangeReason::Attachment,
        at: AT.into(),
    };
    let before = AgentChannelUsageState::empty(creation);
    let mut after = before.clone();
    after.revision = 1;
    after.last_changed_at = Some(AT.into());
    after.active_bindings.push(ActiveChannelBinding {
        reference: binding,
        attached_at: AT.into(),
        first_used_at: None,
        last_used_at: None,
    });
    ChannelUsageEvent {
        operation_id: mutation.operation_id(),
        fingerprint: mutation.fingerprint(),
        actor: mutation.actor,
        at: mutation.at,
        detached_at: None,
        reason: mutation.reason,
        change: mutation.change,
        predecessor: None,
        before,
        after,
    }
}

fn decode<T: DeserializeOwned>(row: &Document) -> Result<T, String> {
    let value = row
        .get("record")
        .ok_or_else(|| "missing fixture record".to_string())?;
    bson::deserialize_from_bson(value.clone()).map_err(|error| error.to_string())
}

fn inconsistent() -> SandboxStoreError {
    SandboxStoreError::Corrupt("channel usage document or index is inconsistent".into())
}

#[test]
fn channel_usage_state_requires_a_positive_bson_long() {
    let event = attach();
    let state = StoredAgentChannelUsage {
        state: event.after.clone(),
        latest_event_digest: event.digest(),
    };
    let row = state_document(&state, 1).unwrap();
    assert_eq!(row.get_str("_id").unwrap(), "agent-one");
    assert_eq!(row.get("document_schema_version"), Some(&Bson::Int64(1)));
    assert_eq!(row.get("revision"), Some(&Bson::Int64(1)));
    assert!(row.get_bool("active").unwrap());
    assert_eq!(read_state(&row, 1, decode), Ok(state.clone()));
    for (field, malformed) in [
        ("_id", Bson::String("agent-two".into())),
        ("document_schema_version", Bson::Int32(1)),
        ("revision", Bson::Int32(1)),
        ("active", Bson::Boolean(false)),
    ] {
        let mut corrupt = row.clone();
        corrupt.insert(field, malformed);
        assert_eq!(read_state(&corrupt, 1, decode), Err(inconsistent()));
    }
    let mut largest = state.clone();
    largest.state.revision = i64::MAX as u64;
    assert_eq!(
        state_document(&largest, 1)
            .unwrap()
            .get_i64("revision")
            .unwrap(),
        i64::MAX
    );
    let empty = StoredAgentChannelUsage {
        state: event.before,
        ..state
    };
    assert_eq!(state_document(&empty, 1), Err(inconsistent()));
}

#[test]
fn channel_usage_event_index_requires_exact_typed_fields() {
    let event = attach();
    let row = event_document(&event, 11).unwrap();
    assert_eq!(row.get_str("_id").unwrap(), event.operation_id.as_str());
    assert_eq!(row.get_str("agent_id").unwrap(), "agent-one");
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 11);
    assert_eq!(row.get_i64("revision").unwrap(), 1);
    assert_eq!(row.get_str("binding_id").unwrap(), "binding-one");
    assert_eq!(read_event(&row, 11, decode), Ok(event.clone()));
    for (field, malformed) in [
        ("_id", Bson::String("different-event".into())),
        ("agent_id", Bson::String("agent-two".into())),
        ("document_schema_version", Bson::Int32(11)),
        ("revision", Bson::Int32(1)),
        ("digest", Bson::String("different-digest".into())),
        ("binding_id", Bson::Null),
        ("binding_id", Bson::String("binding-two".into())),
    ] {
        let mut corrupt = row.clone();
        corrupt.insert(field, malformed);
        assert_eq!(read_event(&corrupt, 11, decode), Err(inconsistent()));
    }
    let mut missing = row;
    missing.remove("binding_id");
    assert_eq!(read_event(&missing, 11, decode), Err(inconsistent()));

    let detached = plan_retained_channel_detachment(
        &event.after,
        &event.after.active_bindings[0].reference,
        &event.actor,
        &"b".repeat(64),
        ChannelBindingChangeReason::Detachment,
        AT,
    )
    .unwrap();
    let mut row = event_document(&detached, 1).unwrap();
    assert!(!row.contains_key("binding_id"));
    assert_eq!(read_event(&row, 1, decode), Ok(detached));
    row.insert("binding_id", Bson::Null);
    assert_eq!(read_event(&row, 1, decode), Err(inconsistent()));
}

#[test]
fn channel_usage_readback_requires_both_records_and_the_requested_agent() {
    let event = attach();
    let state = StoredAgentChannelUsage {
        state: event.after.clone(),
        latest_event_digest: event.digest(),
    };
    let agent = AgentId("agent-one".into());
    assert_eq!(retained_usage_state(None, None, &agent), Ok(None));
    assert_eq!(
        retained_usage_state(Some(state.clone()), Some(event.clone()), &agent),
        Ok(Some(state.clone()))
    );
    assert_eq!(
        retained_usage_state(Some(state.clone()), None, &agent),
        Err(inconsistent())
    );
    assert_eq!(
        retained_usage_state(None, Some(event.clone()), &agent),
        Err(inconsistent())
    );
    assert_eq!(
        retained_usage_state(Some(state), Some(event), &AgentId("agent-two".into())),
        Err(inconsistent())
    );
}

#[test]
fn channel_usage_history_page_pins_predecessor_and_lookahead() {
    let id = AgentId("agent-one".into());
    let first = PageRequest::new(1, None).unwrap();
    assert_eq!(
        history_documents(&id, &first).unwrap(),
        (
            None,
            doc! {"agent_id":"agent-one","revision":{"$gt":0_i64}},
            2
        ),
    );
    let page = PageRequest::new(10, Some("7".into())).unwrap();
    assert_eq!(
        history_documents(&id, &page).unwrap(),
        (
            Some(doc! {"agent_id":"agent-one","revision":7_i64}),
            doc! {"agent_id":"agent-one","revision":{"$gt":7_i64}},
            11,
        ),
    );
    let last = PageRequest {
        limit: 200,
        cursor: Some("9223372036854775807".into()),
    };
    assert_eq!(
        history_documents(&id, &last).unwrap(),
        (
            Some(doc! {"agent_id":"agent-one","revision":i64::MAX}),
            doc! {"agent_id":"agent-one","revision":{"$gt":i64::MAX}},
            201,
        ),
    );
    for cursor in ["", "0", "07", "+7", "-7", "7 ", "７", "9223372036854775808"] {
        let invalid = PageRequest::new(1, Some(cursor.into())).unwrap();
        assert_eq!(
            history_documents(&id, &invalid),
            Err(SandboxStoreError::InvalidPage),
            "cursor {cursor:?}"
        );
    }
    for limit in [0, 201] {
        let invalid = PageRequest {
            limit,
            cursor: None,
        };
        assert_eq!(
            history_documents(&id, &invalid),
            Err(SandboxStoreError::InvalidPage),
            "limit {limit}"
        );
    }
}

#[test]
fn channel_commit_selector_and_revision_floor_are_exact() {
    let event = attach();
    assert_eq!(
        channel_commit_selector(&event.operation_id),
        doc! {"_id": event.operation_id.as_str()},
    );
    assert_eq!(channel_commit_selector("another"), doc! {"_id": "another"});
    assert!(event.same_retained_event(&event.clone()));
    let mut changed = event.clone();
    changed.at = "2026-09-05T00:02:00Z".into();
    assert!(!event.same_retained_event(&changed));
    let mut changed = event.clone();
    changed.before.creation.owner = ResourceOwner::Organization {
        subject: SubjectId::new("fixture-owner"),
    };
    assert!(!event.same_retained_event(&changed));
    let mut changed = event.clone();
    changed.after.last_changed_at = Some("2026-09-05T00:03:00Z".into());
    assert!(!event.same_retained_event(&changed));
    let committed = event.after;
    assert_eq!(require_channel_commit_state(&committed, &committed), Ok(()));
    let mut later = committed.clone();
    later.revision += 1;
    assert_eq!(require_channel_commit_state(&later, &committed), Ok(()));
    assert_eq!(
        require_channel_commit_state(&committed, &later),
        Err(SandboxStoreError::Conflict),
    );
    later.creation.agent_created_at = "2026-09-05T00:00:59Z".into();
    assert_eq!(
        require_channel_commit_state(&later, &committed),
        Err(SandboxStoreError::Conflict),
    );
}
