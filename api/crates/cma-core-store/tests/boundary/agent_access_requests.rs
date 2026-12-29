use cma_core_store::agent_access_requests::{lease_filter, AgentAccessLease, AgentAccessPhase};
use layer2_core::sandbox::agent_access::AgentAccessStatus;
use mongodb::bson::{doc, Bson};

#[test]
fn access_request_phases_keep_their_stored_tags_and_public_status() {
    use AgentAccessPhase as P;
    use AgentAccessStatus as S;
    for (phase, tag, status, wire, terminal, applying) in [
        (P::Pending, "pending", S::Pending, "pending", false, false),
        (
            P::Connecting,
            "connecting",
            S::Connecting,
            "connecting",
            false,
            false,
        ),
        (
            P::WaitingQuiet,
            "waiting_quiet",
            S::Applying,
            "applying",
            false,
            true,
        ),
        (
            P::Updating,
            "updating",
            S::Applying,
            "applying",
            false,
            true,
        ),
        (P::Pausing, "pausing", S::Applying, "applying", false, true),
        (
            P::Granting,
            "granting",
            S::Applying,
            "applying",
            false,
            true,
        ),
        (
            P::Reviving,
            "reviving",
            S::Applying,
            "applying",
            false,
            true,
        ),
        (
            P::Notifying,
            "notifying",
            S::Applying,
            "applying",
            false,
            true,
        ),
        (
            P::Succeeded,
            "succeeded",
            S::Succeeded,
            "succeeded",
            true,
            false,
        ),
        (P::Denied, "denied", S::Denied, "denied", true, false),
        (P::Failed, "failed", S::Failed, "failed", true, false),
    ] {
        assert_eq!(
            mongodb::bson::serialize_to_bson(&phase).unwrap(),
            Bson::String(tag.into())
        );
        assert_eq!(serde_json::to_value(phase).unwrap(), tag);
        assert_eq!(
            serde_json::from_value::<P>(serde_json::json!(tag)).unwrap(),
            phase
        );
        assert_eq!(phase.status(), status);
        assert_eq!(serde_json::to_value(phase.status()).unwrap(), wire);
        assert_eq!(phase.terminal(), terminal);
        assert_eq!(phase.applying(), applying);
    }
    assert!(serde_json::from_value::<P>(serde_json::json!("applying")).is_err());
    assert!(serde_json::from_value::<S>(serde_json::json!("waiting_quiet")).is_err());
}

#[test]
fn access_request_lease_filter_retains_the_exact_fence_and_cutoff() {
    let lease = AgentAccessLease {
        id: "request-fixture".into(),
        token: "lease-fixture".into(),
        holder: "worker-fixture".into(),
        expires_at: 125,
    };
    assert_eq!(
        lease_filter(&lease, 100, 7).to_vec().unwrap(),
        doc! {
            "_id": "request-fixture",
            "document_schema_version": 7_i64,
            "record.lease.id": "request-fixture",
            "record.lease.token": "lease-fixture",
            "record.lease.holder": "worker-fixture",
            "record.lease.expires_at": {"$gt": 100_i64},
        }
        .to_vec()
        .unwrap()
    );
}

use cma_core_store::agent_access_requests::{
    document, read, AgentAccessDecision, AgentAccessProgress, AgentAccessRecord,
    AgentAccessScopeMode,
};
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_io::AgentAuthorizationRevision;
use layer2_core::ServiceId;
use mongodb::bson::Document;

fn pending_document() -> Document {
    doc! {
        "_id": "aar_ddc6b16c8c549278679f348cf437d09b053ccd852776452bc256673e3268d796",
        "document_schema_version": 7_i64,
        "record": {
            "id": "aar_ddc6b16c8c549278679f348cf437d09b053ccd852776452bc256673e3268d796",
            "requester": {
                "agent_id": "agt_fixture", "owner": "fixture-owner", "sandbox_id": "sbx_fixture",
                "conversation": "native-fixture",
                "runtime": {"runtime_id": "runtime-fixture", "runtime_version": "4", "bound_at": "bound"},
                "creation": {
                    "schema_version": 1, "agent_id": "agt_fixture",
                    "agent_created_at": "2026-01-02T03:04:05Z",
                    "sandbox_id": "sbx_fixture", "sandbox_created_at": "2026-01-02T03:04:05Z",
                    "workspace_id": "wsp_fixture", "worktree_id": "wkt_fixture",
                    "owner": {"kind": "person", "subject": "fixture-owner"},
                    "creation_origin": {"kind": "manual"}, "created_by": Bson::Null,
                    "provisioning_origin": {"type": "manual"}, "creation_fingerprint": "fixture",
                },
            },
            "proposal": {"request_key": "request-fixture", "services": ["github"], "reason": "Inspect fixture data"},
            "body_sha256": "9ecf692e8fe799a9739b7d57741bf7745c1c70568acb7215023a668a3e9c6f6a",
            "phase": "pending", "decision": Bson::Null, "lease": Bson::Null,
            "progress": {
                "pause_operation_id": Bson::Null, "grant_generation_floor": Bson::Null,
                "revive_operation_id": Bson::Null, "delivered_credential": Bson::Null,
                "delivered_runtime": Bson::Null, "notification_command_id": Bson::Null,
            },
            "approved_at": Bson::Null, "retry_at": 0_i64, "created_at": "created",
            "updated_at": "updated", "revision": 1_i64, "error": Bson::Null,
        },
    }
}

fn decode(value: &Document) -> Result<AgentAccessRecord, String> {
    if !matches!(value.get_i64("document_schema_version"), Ok(7)) {
        return Err("unexpected schema version".into());
    }
    mongodb::bson::deserialize_from_bson(value["record"].clone()).map_err(|error| error.to_string())
}

#[test]
fn access_request_record_preserves_the_exact_previous_document_and_view() {
    let stored = pending_document();
    let record = read(&stored, decode).unwrap();
    assert_eq!(record.scope_mode, AgentAccessScopeMode::Additive);
    assert_eq!(record.progress, AgentAccessProgress::default());
    assert_eq!(
        document(&record, 7).unwrap().to_vec().unwrap(),
        stored.to_vec().unwrap()
    );
    assert_eq!(
        serde_json::to_value(record.view()).unwrap(),
        serde_json::json!({
            "id":"aar_ddc6b16c8c549278679f348cf437d09b053ccd852776452bc256673e3268d796",
            "agent_id":"agt_fixture", "status":"pending", "services":["github"],
            "reason":"Inspect fixture data",
        })
    );
    assert_eq!(record.approved_services(), Err(AgentAccessError::Conflict));
    assert_eq!(record.approved_connection(), None);
    assert_eq!(record.approved_connection_binding(), None);
    let mut changed = stored.clone();
    changed.insert("_id", "another-request");
    assert_eq!(read(&changed, decode), Err(AgentAccessError::Unavailable));
    changed.insert("document_schema_version", 8_i64);
    assert_eq!(read(&changed, decode), Err(AgentAccessError::Unavailable));
    let mut changed = stored.clone();
    changed
        .get_document_mut("record")
        .unwrap()
        .insert("unknown", true);
    assert_eq!(read(&changed, decode), Err(AgentAccessError::Unavailable));
    let mut changed = stored;
    changed
        .get_document_mut("record")
        .unwrap()
        .insert("revision", 0_i64);
    assert_eq!(read(&changed, decode), Err(AgentAccessError::Unavailable));
}

#[test]
fn access_request_document_refuses_inconsistent_phase_evidence() {
    use AgentAccessPhase::*;
    let mut record = read(&pending_document(), decode).unwrap();
    record.phase = Denied;
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.decision = Some(AgentAccessDecision::Denied {
        command_key_hash: "denial".into(),
    });
    assert!(document(&record, 7).is_ok());
    record.phase = Pending;
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.phase = Connecting;
    record.decision = Some(AgentAccessDecision::Approved {
        command_key_hash: "a".repeat(64),
        services: vec![ServiceId::new("github")],
        connection: None,
        connection_binding: None,
        authorization: AgentAuthorizationRevision {
            replay_principal: None,
            authority_id: "personal:fixture".into(),
            policy_revision: 1,
            grant_revision: None,
        },
    });
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.approved_at = Some("approved".into());
    assert!(document(&record, 7).is_ok());
    assert_eq!(
        record.approved_services().unwrap(),
        &[ServiceId::new("github")]
    );
    record.phase = Pausing;
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.progress.pause_operation_id = Some("pause".into());
    assert!(document(&record, 7).is_ok());
    record.phase = Reviving;
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.progress.grant_generation_floor = Some(1);
    assert!(document(&record, 7).is_ok());
    record.phase = Succeeded;
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
}

#[test]
fn access_request_progress_keeps_legacy_generation_and_existing_evidence() {
    let mut progress = AgentAccessProgress::default();
    assert_eq!(progress.delivered_conversation_generation(), None);
    let mut legacy_runtime = read(&pending_document(), decode).unwrap().requester.runtime;
    legacy_runtime.provision_generation = Some(4);
    progress.delivered_runtime = Some(legacy_runtime);
    assert_eq!(progress.delivered_conversation_generation(), Some(4));
    assert!(progress.extends(&AgentAccessProgress::default()));
    let previous = progress.clone();
    progress.grant_generation_floor = Some(6);
    assert!(progress.extends(&previous));
    progress.delivered_conversation_generation = Some(8);
    assert_eq!(progress.delivered_conversation_generation(), Some(8));
    assert!(!progress.extends(&previous));
    progress.delivered_conversation_generation = None;
    progress.delivered_runtime = None;
    assert!(!progress.extends(&previous));
}

#[test]
fn access_request_owner_authority_keeps_the_retained_policy_and_token_grammar() {
    use cma_core_store::agent_access_requests::valid_owner_authorization;

    let mut value = AgentAuthorizationRevision {
        replay_principal: None,
        authority_id: "personal:fixture".into(),
        policy_revision: 1,
        grant_revision: None,
    };
    assert!(valid_owner_authorization(&value));
    value.policy_revision = 0;
    assert!(!valid_owner_authorization(&value));
    value.policy_revision = 1;
    value.grant_revision = Some(1);
    assert!(!valid_owner_authorization(&value));
    value.grant_revision = None;
    for id in ["personal:", "personal:line\nbreak", "owner-api:abcdef:10"] {
        value.authority_id = id.into();
        assert!(!valid_owner_authorization(&value));
    }
    let lower = "a".repeat(64);
    for (id, expected) in [
        (format!("owner-api:{lower}:1"), true),
        (format!("owner-api:{lower}:+001"), true),
        (format!("owner-api:{lower}:0"), false),
        (format!("owner-api:{lower}:18446744073709551616"), false),
        (format!("owner-api:{}:1", "A".repeat(64)), false),
    ] {
        value.authority_id = id;
        assert_eq!(valid_owner_authorization(&value), expected);
    }
}

#[test]
fn access_request_document_enforces_notification_attempt_and_sequence_bounds() {
    use cma_core_store::agent_access_requests::{
        AgentAccessHotUpdate, AgentAccessNotificationIntent,
    };
    use layer2_core::sandbox::SandboxCredentialAuthority;

    let mut record = read(&pending_document(), decode).unwrap();
    record.phase = AgentAccessPhase::Notifying;
    record.approved_at = Some("approved".into());
    record.decision = Some(AgentAccessDecision::Approved {
        command_key_hash: "a".repeat(64),
        services: vec![ServiceId::new("github")],
        connection: None,
        connection_binding: None,
        authorization: AgentAuthorizationRevision {
            replay_principal: None,
            authority_id: "personal:fixture".into(),
            policy_revision: 1,
            grant_revision: None,
        },
    });
    let mut runtime = record.requester.runtime.clone();
    runtime.provision_generation = Some(3);
    record.progress = AgentAccessProgress {
        hot_update: Some(AgentAccessHotUpdate {
            runtime: runtime.clone(),
            lifecycle_next_authority: 1,
        }),
        grant_generation_floor: Some(2),
        delivered_runtime: Some(runtime),
        delivered_credential: Some(SandboxCredentialAuthority {
            generation: 2,
            provider_key_id: "key-fixture".into(),
            provider_state_version: 1,
            issued_at: "issued".into(),
            expires_at: "expires".into(),
            grant_fingerprint: "grant-fixture".into(),
        }),
        ..AgentAccessProgress::default()
    };
    let accepted = AgentAccessNotificationIntent {
        attempt: 64,
        agent_revision: i64::MAX as u64,
        target_turn: Some(i64::MAX as u64),
        previous_commands: vec![],
    };
    record.progress.notification_intent = Some(accepted.clone());
    assert!(document(&record, 7).is_ok());
    for refused in [
        AgentAccessNotificationIntent {
            attempt: 0,
            previous_commands: vec![layer2_core::ids::AgentCommandId::generate()],
            ..accepted.clone()
        },
        AgentAccessNotificationIntent {
            attempt: 65,
            ..accepted.clone()
        },
        AgentAccessNotificationIntent {
            agent_revision: i64::MAX as u64 + 1,
            ..accepted.clone()
        },
        AgentAccessNotificationIntent {
            agent_revision: 0,
            ..accepted.clone()
        },
        AgentAccessNotificationIntent {
            target_turn: Some(0),
            ..accepted.clone()
        },
        AgentAccessNotificationIntent {
            target_turn: Some(i64::MAX as u64 + 1),
            ..accepted
        },
    ] {
        record.progress.notification_intent = Some(refused);
        assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    }
}

#[test]
fn access_request_document_requires_exact_nonterminal_worker_custody() {
    let mut record = read(&pending_document(), decode).unwrap();
    let accepted = AgentAccessLease {
        id: record.id.clone(),
        token: "lease-token".into(),
        holder: "worker-fixture".into(),
        expires_at: 1,
    };
    record.lease = Some(accepted.clone());
    assert!(document(&record, 7).is_ok());
    for refused in [
        AgentAccessLease {
            id: "different-request".into(),
            ..accepted.clone()
        },
        AgentAccessLease {
            token: String::new(),
            ..accepted.clone()
        },
        AgentAccessLease {
            holder: String::new(),
            ..accepted.clone()
        },
        AgentAccessLease {
            expires_at: 0,
            ..accepted.clone()
        },
    ] {
        record.lease = Some(refused);
        assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    }
    record.lease = Some(accepted);
    record.phase = AgentAccessPhase::Failed;
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.lease = None;
    assert!(document(&record, 7).is_ok());
}

#[test]
fn notification_payload_retains_its_message_key_and_dispatch() {
    use cma_core_store::agent_access_requests::AgentAccessNotificationIntent;
    use layer2_core::sandbox::agent_io::{AgentCommand, AgentInput};

    let mut record = read(&pending_document(), decode).unwrap();
    assert_eq!(record.notification_text(), Err(AgentAccessError::Conflict));

    record.id = "request-fixture".into();
    record.decision = Some(AgentAccessDecision::Approved {
        services: vec![ServiceId::new("calendar"), ServiceId::new("github")],
        command_key_hash: "a".repeat(64),
        connection: None,
        connection_binding: None,
        authorization: AgentAuthorizationRevision {
            replay_principal: None,
            authority_id: "personal:owner".into(),
            policy_revision: 1,
            grant_revision: None,
        },
    });
    let text = "The owner approved service access request request-fixture. The updated agent key has been delivered to this Sandbox with access to: calendar, github. Continue the original task in this conversation and retry the service operation that needed access. Do not print or reveal credentials.";
    assert_eq!(record.notification_text().unwrap(), text);
    assert_eq!(
        record.notification_key(),
        "agent-access:request-fixture:ready"
    );
    assert_eq!(
        record.notification_command().unwrap(),
        AgentCommand::message(text.into()),
    );

    record.progress.notification_intent = Some(AgentAccessNotificationIntent {
        attempt: 0,
        agent_revision: 1,
        target_turn: Some(4),
        previous_commands: vec![],
    });
    assert_eq!(
        record.notification_key(),
        "agent-access:request-fixture:ready"
    );
    assert_eq!(
        record.notification_command().unwrap(),
        AgentCommand::Steer {
            input: AgentInput::text(text.into())
        },
    );
    record
        .progress
        .notification_intent
        .as_mut()
        .unwrap()
        .attempt = 2;
    assert_eq!(
        record.notification_key(),
        "agent-access:request-fixture:ready:2"
    );
}
