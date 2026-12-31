use cma_sandbox_domain::provenance_records::{
    same_agent_creation_provenance, AgentCreationCategory, AgentCreationOrigin,
    AgentCreationProvenance, AgentOrigin,
};
use cma_types::{
    resource_access::{ResourceActor, ResourceOwner},
    AgentId, LaunchId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use serde_json::json;

#[test]
fn creation_category_tracks_each_origin() {
    let channel = AgentCreationOrigin::ChannelBridge {
        bridge_id: "bridge".into(),
        partition_id: "partition".into(),
        generation: 7,
        source_reference: "source".into(),
    };
    for (origin, expected, wire) in [
        (
            AgentCreationOrigin::Manual,
            AgentCreationCategory::Manual,
            "manual",
        ),
        (
            original().creation_origin,
            AgentCreationCategory::Trigger,
            "trigger",
        ),
        (
            channel,
            AgentCreationCategory::ChannelBridge,
            "channel_bridge",
        ),
        (
            AgentCreationOrigin::LegacyUnknown,
            AgentCreationCategory::LegacyUnknown,
            "legacy_unknown",
        ),
    ] {
        assert_eq!(origin.category(), expected);
        assert_eq!(
            serde_json::to_value(origin.category()).unwrap(),
            json!(wire)
        );
    }
}

fn original() -> AgentCreationProvenance {
    AgentCreationProvenance {
        schema_version: 1,
        agent_id: AgentId("agent".into()),
        agent_created_at: "2026-08-01T01:00:00Z".into(),
        sandbox_id: SandboxId("sandbox".into()),
        sandbox_created_at: "2026-08-01T00:00:00Z".into(),
        workspace_id: WorkspaceId("workspace".into()),
        worktree_id: WorktreeId("tree".into()),
        owner: ResourceOwner::Person {
            subject: SubjectId("owner".into()),
        },
        creation_origin: AgentCreationOrigin::Trigger {
            trigger_id: "trigger".into(),
            launch_id: "launch".into(),
            launching_actor: Some(ResourceActor::Trigger {
                subject: SubjectId("launcher".into()),
                launch_id: LaunchId("launch".into()),
            }),
        },
        created_by: Some(ResourceActor::Api {
            subject: SubjectId("owner".into()),
            delegation_id: Some("delegation".into()),
        }),
        provisioning_origin: AgentOrigin::Trigger {
            trigger_id: "trigger".into(),
            launch_id: "launch".into(),
        },
        creation_fingerprint: "fingerprint".into(),
    }
}

fn check_change(label: &str, original: &AgentCreationProvenance, changed: &AgentCreationProvenance) {
    assert_ne!(original, changed, "{label}");
    assert!(!same_agent_creation_provenance(original, changed), "{label}");
    assert!(!same_agent_creation_provenance(changed, original), "{label}");
}

#[test]
fn provenance_matches_every_retained_field_and_variant() {
    let retained = original();
    let wire = serde_json::to_value(&retained).unwrap();
    assert_eq!(wire["owner"]["kind"], json!("person"));
    assert_eq!(wire["created_by"]["kind"], json!("api"));
    assert_eq!(wire["creation_origin"]["kind"], json!("trigger"));
    assert_eq!(wire["provisioning_origin"]["type"], json!("trigger"));
    let returned = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(retained, returned);
    assert!(same_agent_creation_provenance(&retained, &returned));

    for (field, value) in [
        ("schema_version", json!(2)),
        ("agent_id", json!("another-agent")),
        ("agent_created_at", json!("2026-08-01T01:00:01Z")),
        ("sandbox_id", json!("another-sandbox")),
        ("sandbox_created_at", json!("2026-08-01T00:00:01Z")),
        ("workspace_id", json!("another-workspace")),
        ("worktree_id", json!("another-tree")),
        ("owner", json!({"kind":"organization", "subject":"owner"})),
        ("owner", json!({"kind":"person", "subject":"another-owner"})),
        ("creation_origin", json!({"kind":"manual"})),
        ("creation_origin", json!({"kind":"trigger", "trigger_id":"trigger", "launch_id":"launch", "launching_actor":null})),
        ("creation_origin", json!({"kind":"trigger", "trigger_id":"other", "launch_id":"launch", "launching_actor":null})),
        ("created_by", json!(null)),
        ("created_by", json!({"kind":"human", "subject":"owner"})),
        ("created_by", json!({"kind":"api", "subject":"owner", "delegation_id":"different"})),
        ("created_by", json!({"kind":"api", "subject":"owner", "delegation_id":null})),
        ("provisioning_origin", json!({"type":"trigger", "trigger_id":"trigger", "launch_id":"different"})),
        ("provisioning_origin", json!({"type":"manual"})),
        ("creation_fingerprint", json!("different-fingerprint")),
    ] {
        let mut changed = wire.clone();
        changed[field] = value;
        check_change(field, &retained, &serde_json::from_value(changed).unwrap());
    }

    for (path, value) in [
        (["creation_origin", "trigger_id", ""], "different"),
        (["creation_origin", "launch_id", ""], "different"),
        (["creation_origin", "launching_actor", "subject"], "different"),
        (["creation_origin", "launching_actor", "launch_id"], "different"),
        (["provisioning_origin", "trigger_id", ""], "different"),
        (["created_by", "subject", ""], "different"),
    ] {
        let [record, field, nested] = path;
        let mut changed = wire.clone();
        if nested.is_empty() {
            changed[record][field] = json!(value);
        } else {
            changed[record][field][nested] = json!(value);
        }
        check_change(field, &retained, &serde_json::from_value(changed).unwrap());
    }
}

#[test]
fn channel_and_other_provisioning_payloads_preserve_literal_identity() {
    let mut wire = serde_json::to_value(original()).unwrap();
    wire["owner"] = json!({"kind":"organization", "subject":"owner"});
    wire["creation_origin"] = json!({"kind":"channel_bridge", "bridge_id":"bridge", "partition_id":"partition", "generation":7, "source_reference":"source"});
    wire["created_by"] = json!({"kind":"channel", "bridge_id":"bridge", "grant_id":"grant", "platform":"platform", "chat_id":"chat", "sender_id":"sender"});
    wire["provisioning_origin"] = json!({"type":"workspace_profile", "index":3});
    let retained = serde_json::from_value(wire.clone()).unwrap();
    assert!(same_agent_creation_provenance(&retained, &retained));

    for (record, field, value) in [
        ("owner", "subject", json!("different")),
        ("creation_origin", "bridge_id", json!("different")),
        ("creation_origin", "partition_id", json!("different")),
        ("creation_origin", "generation", json!(8)),
        ("creation_origin", "source_reference", json!("different")),
        ("created_by", "bridge_id", json!("different")),
        ("created_by", "grant_id", json!("different")),
        ("created_by", "platform", json!("different")),
        ("created_by", "chat_id", json!("different")),
        ("created_by", "sender_id", json!("different")),
        ("provisioning_origin", "index", json!(4)),
    ] {
        let mut changed = wire.clone();
        changed[record][field] = value;
        check_change(field, &retained, &serde_json::from_value(changed).unwrap());
    }

    wire["creation_origin"] = json!({"kind":"legacy_unknown"});
    wire["provisioning_origin"] = json!({"type":"lifecycle", "operation_id":"operation"});
    wire["created_by"] = json!({"kind":"human", "subject":"owner"});
    let retained = serde_json::from_value(wire.clone()).unwrap();
    let copy = serde_json::from_value(wire.clone()).unwrap();
    assert!(same_agent_creation_provenance(&retained, &copy));
    wire["provisioning_origin"]["operation_id"] = json!("different");
    check_change("operation_id", &retained, &serde_json::from_value(wire.clone()).unwrap());
    wire["provisioning_origin"]["operation_id"] = json!("operation");
    wire["creation_origin"] = json!({"kind":"manual"});
    check_change("legacy origin", &retained, &serde_json::from_value(wire).unwrap());
}
