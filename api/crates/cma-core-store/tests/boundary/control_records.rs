use cma_core_store::sandbox_control_storage::records::rules::{control_index_agrees, IndexValue};
use IndexValue::{Flag, Signed, Text, Unusable};

#[test]
fn record_write_validates_before_encoding_the_same_row() {
    use cma_core_store::sandbox_control_storage::records::rules::validated_control_write;

    let record = "command-a";
    let invalid: Result<u64, &str> = validated_control_write(
        &record,
        |value| {
            assert!(std::ptr::eq(value, &record));
            Err("invalid record")
        },
        |_| panic!("invalid record was encoded"),
    );
    assert_eq!(invalid, Err("invalid record"));

    let refused: Result<u64, &str> = validated_control_write(
        &record,
        |_| Ok(()),
        |value| {
            assert!(std::ptr::eq(value, &record));
            Err("codec failed")
        },
    );
    assert_eq!(refused, Err("codec failed"));
    let document: Result<_, &str> =
        validated_control_write(&record, |_| Ok(()), |value| Ok(*value));
    assert_eq!(document, Ok("command-a"));
}

pub(super) fn queued_pause() -> layer2_core::sandbox::control::SandboxControlRecord {
    use layer2_core::ids::SandboxCommandId;
    use layer2_core::resource_access::{
        ResourceActor, ResourceAuthorityObservation, ResourceAuthorizationAudit,
        ResourceAuthorizationBasis, ResourceCapability, ResourceOwner, ResourceTarget,
    };
    use layer2_core::sandbox::{
        agent_io::AgentAuthorizationRevision,
        control::{
            SandboxControl, SandboxControlEnvelope, SandboxControlRecord, SandboxControlStatus,
        },
    };
    use layer2_core::{SandboxId, SubjectId};

    let command = SandboxControl::Pause;
    let owner = ResourceOwner::Person {
        subject: SubjectId::new("owner-a"),
    };
    let actor = ResourceActor::Human {
        subject: SubjectId::new("owner-a"),
    };
    let sandbox_id = SandboxId("sbx_a".into());
    let admitted = "2026-12-31T00:00:00Z";
    let deadline = "2026-12-31T00:05:00Z";
    SandboxControlRecord {
        schema_version: 1,
        envelope: SandboxControlEnvelope {
            command_id: SandboxCommandId("scmd_a".into()),
            sandbox_id: sandbox_id.clone(),
            sandbox_created_at: admitted.into(),
            owner: owner.clone(),
            actor: actor.clone(),
            authorization: AgentAuthorizationRevision {
                authority_id: "sign-in-a".into(),
                policy_revision: 1,
                grant_revision: None,
                replay_principal: None,
            },
            command,
            expected_revision: 1,
            request_fingerprint: command.fingerprint(1),
        },
        key_sha256: "a".repeat(64),
        admitted_at: admitted.into(),
        queue_deadline: deadline.into(),
        status: SandboxControlStatus::Queued,
        revision: 1,
        admission_audit: ResourceAuthorizationAudit {
            target: ResourceTarget::Sandbox {
                sandbox_id: sandbox_id.clone(),
            },
            sandbox_id,
            sandbox_created_at: admitted.into(),
            owner,
            actor,
            policy_revision: 0,
            capability: ResourceCapability::ManageSandbox,
            captured_at: admitted.into(),
            observations: vec![ResourceAuthorityObservation {
                capabilities: vec![ResourceCapability::ManageSandbox],
                basis: ResourceAuthorizationBasis::PersonalOwner,
            }],
        },
        execution_audit: None,
    }
}

#[test]
fn control_document_keeps_the_validated_record_and_its_indexed_copies() {
    use cma_core_store::sandbox_control_storage::records::{document, read};
    use layer2_core::sandbox::control::SandboxControlError;

    let mut record = queued_pause();
    let deadline = record.queue_deadline.clone();
    let stored = document(&record).unwrap();
    assert_eq!(stored.get_str("_id").unwrap(), "scmd_a");
    assert_eq!(stored.get_str("sandbox_id").unwrap(), "sbx_a");
    assert!(stored.get_bool("queued").unwrap());
    assert_eq!(stored.get_i64("revision").unwrap(), 1);
    assert_eq!(stored.get_str("queue_deadline").unwrap(), deadline);
    assert_eq!(read(&stored).unwrap(), record);
    for key in stored.keys().filter(|key| *key != "record") {
        let mut changed = stored.clone();
        changed.insert(key, 7_i64);
        let refused = read(&changed).map(|_| key);
        assert_eq!(refused, Err(SandboxControlError::Corrupt));
    }

    for (key, wrong) in [
        ("_id", mongodb::bson::Bson::Null),
        ("revision", mongodb::bson::Bson::Int32(1)),
        ("queued", mongodb::bson::Bson::Int32(1)),
    ] {
        let mut changed = stored.clone();
        changed.insert(key, wrong);
        assert_eq!(read(&changed), Err(SandboxControlError::Corrupt));
        changed.remove(key);
        assert_eq!(read(&changed), Err(SandboxControlError::Corrupt));
    }

    record.revision = 2;
    assert_eq!(document(&record), Err(SandboxControlError::Corrupt));
}

#[test]
fn record_readback_preserves_refusal_order_and_exact_row() {
    use cma_core_store::sandbox_control_storage::records::rules::indexed_control_read;

    const MISMATCH: &str = "indexes disagree";
    assert_eq!(
        indexed_control_read(
            Err::<u32, _>("decode failed"),
            |_| panic!("invalid record was compared"),
            MISMATCH
        ),
        Err("decode failed")
    );
    assert_eq!(
        indexed_control_read(
            Ok("record-a"),
            |record| {
                assert_eq!(*record, "record-a");
                Err("projection failed")
            },
            MISMATCH
        ),
        Err("projection failed")
    );
    assert_eq!(
        indexed_control_read(Ok("record-a"), |record| Ok(*record == "record-b"), MISMATCH),
        Err(MISMATCH)
    );
    assert_eq!(
        indexed_control_read(Ok("record-b"), |record| Ok(*record == "record-b"), MISMATCH),
        Ok("record-b")
    );
}

#[test]
fn control_indexes_keep_exact_identity_and_bson_types() {
    assert!(control_index_agrees(
        "sandbox_id",
        Text("sbx_a"),
        Text("sbx_a")
    ));
    assert!(!control_index_agrees(
        "sandbox_id",
        Text("sbx_b"),
        Text("sbx_a")
    ));
    assert!(!control_index_agrees("revision", Unusable, Signed(1)));
    assert!(!control_index_agrees("revision", Text("1"), Signed(1)));
    assert!(!control_index_agrees("queued", Flag(false), Flag(true)));
    assert!(control_index_agrees("record", Unusable, Unusable));
}

#[test]
fn pending_custody_uses_a_unique_sandbox_index_only_while_queued() {
    use cma_core_store::sandbox_control_storage::records::indexes;
    use mongodb::bson::doc;

    let models = indexes();
    let names: Vec<_> = models
        .iter()
        .map(|model| model.options.as_ref().unwrap().name.as_deref().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "sandbox_control_observations",
            "sandbox_control_idempotency",
            "sandbox_control_discovery",
            "sandbox_control_applied_history",
            "sandbox_control_pending",
        ]
    );
    let pending = &models[4];
    let options = pending.options.as_ref().unwrap();
    assert_eq!(pending.keys, doc! { "sandbox_id": 1 });
    assert_eq!(options.unique, Some(true));
    assert_eq!(
        options.partial_filter_expression,
        Some(doc! { "queued": true })
    );

    let history = &models[3];
    let options = history.options.as_ref().unwrap();
    let expected = doc! { "sandbox_id": 1, "record.status.at": 1 };
    assert!(history.keys.iter().eq(expected.iter()));
    assert_eq!(options.unique, Some(false));
    assert_eq!(
        options.partial_filter_expression,
        Some(doc! { "queued": false })
    );
}

#[test]
fn command_record_projection_keeps_exact_indexed_values() {
    use cma_core_store::sandbox_control_storage::records::rules::control_record_index_plan;
    let plan = control_record_index_plan(
        "command-a",
        1,
        "sandbox-b",
        "owner-scope",
        "digest",
        true,
        2,
        "2026-12-31T00:00:00Z",
    );
    assert_eq!(plan.id, ("_id", "command-a"));
    assert_eq!(plan.schema, ("document_schema_version", 1));
    assert_eq!(plan.sandbox, ("sandbox_id", "sandbox-b"));
    assert_eq!(plan.scope, ("scope", "owner-scope"));
    assert_eq!(plan.key, ("key_sha256", "digest"));
    assert_eq!(plan.queued, ("queued", true));
    assert_eq!(plan.revision, ("revision", 2));
    assert_eq!(plan.deadline, ("queue_deadline", "2026-12-31T00:00:00Z"));
    assert_eq!(plan.record, "record");
}
