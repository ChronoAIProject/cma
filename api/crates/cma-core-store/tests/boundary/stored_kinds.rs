//! Every stored type and every error reaches its rule under its own name.

use super::image_update_permits::original;
use super::retained_decisions::{agent, sandbox};
use cma_core_store::create_rollback::rollback_home::stored_document;
use cma_core_store::create_rollback::rollback_home_rules::StoredDocument;
use cma_core_store::guarded::GuardedWriteError;
use cma_core_store::lifecycle_execution::agents::LifecycleLoadError;
use cma_core_store::sandbox_storage::agent_records::{lease_column, rules::LeaseColumn};
use cma_core_store::sandbox_storage::event_append::EventAppendError;
use cma_core_store::sandbox_storage::legacy_sessions::{rules::LegacyWriteRefusal, write_refusal};
use cma_core_store::sandbox_storage::reopen_history::rules::{ReceiptSource, StoredSequence};
use cma_core_store::sandbox_storage::reopen_history::{
    receipt_source, sourced, stored_sequence, Receipt,
};
use cma_core_store::sandbox_storage::sandbox_records::{rules::TextColumn, text_column};
use cma_core_store::sandbox_transactions::aggregate_commit::fence_error;
use cma_core_store::sandbox_transactions::operation_phase::guarded_error;
use cma_core_store::sandbox_transactions::phase_write::{driver_error, store_error};
use cma_core_store::sandbox_transactions::repository_failure::{
    agent_operation, sandbox_operation,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::work_publication::FenceError;
use layer2_core::sandbox::{
    AgentOrigin, RetainedReopenAccepted, RetainedReopenProof, RetainedReopenReceipt,
    RetainedSuspendedReopenProof, RetainedSuspendedReopenReceipt, SandboxOrigin, SandboxStoreError,
    TypedFailure,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Bson};
use mongodb::error::Error;

#[test]
fn every_stored_type_keeps_its_name() {
    let inner = doc! {"kept": true};
    let row = doc! {
        "null": Bson::Null, "text": "at", "long": 7_i64, "int": 7_i32, "double": 7.0,
        "document": inner.clone(), "list": [inner.clone()],
    };
    assert!(matches!(lease_column(&row, "none"), LeaseColumn::Missing));
    assert!(matches!(lease_column(&row, "null"), LeaseColumn::Null));
    assert!(matches!(
        lease_column(&row, "text"),
        LeaseColumn::Text("at")
    ));
    assert!(matches!(lease_column(&row, "long"), LeaseColumn::Signed(7)));
    assert!(matches!(text_column(&row, "none"), TextColumn::Missing));
    assert!(matches!(text_column(&row, "null"), TextColumn::Null));
    assert!(matches!(text_column(&row, "text"), TextColumn::Text("at")));
    assert_eq!(stored_sequence(&row, "none"), StoredSequence::Absent);
    assert_eq!(stored_sequence(&row, "long"), StoredSequence::Long(7));
    assert_eq!(stored_document(&row, "none"), StoredDocument::Missing);
    assert_eq!(
        stored_document(&row, "document"),
        StoredDocument::Document(&inner)
    );
    for field in ["int", "double", "document", "list"] {
        assert!(matches!(lease_column(&row, field), LeaseColumn::Other));
        assert!(matches!(text_column(&row, field), TextColumn::Other));
    }
    assert!(matches!(text_column(&row, "long"), TextColumn::Other));
    for field in ["null", "text", "int", "double", "document", "list"] {
        assert_eq!(stored_sequence(&row, field), StoredSequence::Other);
    }
    for field in ["null", "text", "long", "int", "double", "list"] {
        assert_eq!(stored_document(&row, field), StoredDocument::Other);
    }
    // Each reader accepts only its own types among all that the driver has.
    for (kind, value) in super::bson_values::every_value() {
        let row = doc! {"field": value};
        let lease = lease_column(&row, "field");
        assert!(
            match kind {
                "Null" => matches!(lease, LeaseColumn::Null),
                "String" => matches!(lease, LeaseColumn::Text("1")),
                "Int64" => matches!(lease, LeaseColumn::Signed(3)),
                _ => matches!(lease, LeaseColumn::Other),
            },
            "{kind}"
        );
        let text = text_column(&row, "field");
        assert!(
            match kind {
                "Null" => matches!(text, TextColumn::Null),
                "String" => matches!(text, TextColumn::Text("1")),
                _ => matches!(text, TextColumn::Other),
            },
            "{kind}"
        );
        let sequence = match kind {
            "Int64" => StoredSequence::Long(3),
            _ => StoredSequence::Other,
        };
        assert_eq!(stored_sequence(&row, "field"), sequence, "{kind}");
        let payload = doc! {"value": 1};
        let document = match kind {
            "Document" => StoredDocument::Document(&payload),
            _ => StoredDocument::Other,
        };
        assert_eq!(stored_document(&row, "field"), document, "{kind}");
    }
}

#[test]
fn every_error_keeps_its_kind_and_text() {
    let driver = || Error::custom("driver");
    let text = driver().to_string();
    let refusal = || SandboxStoreError::Conflict;
    for kept in [
        ApplyError::from(GuardedWriteError::Mongo(driver())),
        ApplyError::from(EventAppendError::Driver(driver())),
        ApplyError::from(LifecycleLoadError::Driver(driver())),
        fence_error(FenceError::Driver(driver())),
    ] {
        assert_eq!(driver_error(&kept).unwrap().to_string(), text);
        assert!(
            matches!(store_error(kept), SandboxStoreError::Unavailable(message) if message == text)
        );
    }
    for refused in [
        ApplyError::from(EventAppendError::Domain(refusal())),
        ApplyError::from(LifecycleLoadError::Domain(refusal())),
        fence_error(FenceError::Domain(refusal())),
    ] {
        assert!(driver_error(&refused).is_none());
        assert!(matches!(store_error(refused), SandboxStoreError::Conflict));
    }
    let invalid = || GuardedWriteError::Invalid("no fence".into());
    for corrupt in [
        store_error(ApplyError::from(invalid())),
        guarded_error(invalid()),
    ] {
        assert!(matches!(corrupt, SandboxStoreError::Corrupt(message) if message == "no fence"));
    }
    assert!(
        matches!(guarded_error(GuardedWriteError::Mongo(driver())), SandboxStoreError::Unavailable(message) if message == text)
    );
}

#[test]
fn only_a_lifecycle_origin_names_an_operation() {
    let operation = || "operation".to_owned();
    let mut agent = agent();
    for (origin, named) in [
        (AgentOrigin::Manual, None),
        (AgentOrigin::WorkspaceProfile { index: 1 }, None),
        (
            AgentOrigin::Trigger {
                trigger_id: operation(),
                launch_id: operation(),
            },
            None,
        ),
        (
            AgentOrigin::Lifecycle {
                operation_id: operation(),
            },
            Some("operation"),
        ),
    ] {
        agent.origin = origin;
        assert_eq!(agent_operation(&agent), named);
    }
    let mut sandbox = sandbox();
    for (origin, named) in [
        (SandboxOrigin::Manual, None),
        (
            SandboxOrigin::Trigger {
                launch_id: operation(),
            },
            None,
        ),
        (
            SandboxOrigin::Lifecycle {
                operation_id: operation(),
            },
            Some("operation"),
        ),
    ] {
        sandbox.origin = origin;
        assert_eq!(sandbox_operation(&sandbox), named);
    }
}

fn accepted(operation: &str) -> RetainedReopenAccepted {
    RetainedReopenAccepted {
        operation_id: operation.into(),
        revision: 2,
        accepted_at: "2027-01-01T00:00:00Z".into(),
    }
}

fn idle(operation: &str) -> Receipt {
    Receipt::Idle(RetainedReopenReceipt {
        version: 1,
        owner: SubjectId("idle-owner".into()),
        sandbox_id: SandboxId("sbx_reopened".into()),
        expected_revision: 1,
        key_sha256: "a".repeat(64),
        snapshot_sha256: "b".repeat(64),
        result_sha256: "c".repeat(64),
        original_failure: TypedFailure {
            class: "runtime_lost".into(),
            detail: "fixture".into(),
        },
        proof: RetainedReopenProof {
            expected_runtime: original(),
            observed_boot: "d".repeat(32),
            home_identity: "e".repeat(64),
            provider_plan: serde_json::Value::Null,
            provider_plan_sha256: "f".repeat(64),
            histories: Vec::new(),
        },
        accepted: accepted(operation),
    })
}

fn suspended() -> Receipt {
    Receipt::Suspended(RetainedSuspendedReopenReceipt {
        version: 2,
        sandbox_id: SandboxId("sbx_reopened".into()),
        owner: SubjectId("suspended-owner".into()),
        expected_revision: 4,
        key_sha256: "1".repeat(64),
        snapshot_sha256: "2".repeat(64),
        settled_sha256: "3".repeat(64),
        authority_generation: 5,
        event_seq: 9,
        proof: RetainedSuspendedReopenProof {
            binding: original(),
            home_identity: "e".repeat(64),
        },
        accepted: accepted("suspended-operation"),
    })
}

#[test]
fn every_receipt_names_its_source() {
    let numbered = format!("retained-reopen:{}:7", "a".repeat(64));
    for (receipt, source, owner, revision, operation) in [
        (
            idle(&numbered),
            ReceiptSource::Idle { numbered: Some(7) },
            "idle-owner",
            1,
            numbered.as_str(),
        ),
        (
            idle("another-operation"),
            ReceiptSource::Idle { numbered: None },
            "idle-owner",
            1,
            "another-operation",
        ),
        (
            suspended(),
            ReceiptSource::Suspended { event: 9 },
            "suspended-owner",
            4,
            "suspended-operation",
        ),
    ] {
        assert_eq!(receipt_source(&receipt), source);
        let (kept, replay) = sourced(receipt);
        assert_eq!(kept, source);
        assert_eq!(replay.owner.as_str(), owner);
        assert_eq!(replay.expected_revision, revision);
        assert_eq!(replay.accepted.operation_id, operation);
    }
}

#[test]
fn a_refused_legacy_write_keeps_its_error() {
    assert!(matches!(
        write_refusal(LegacyWriteRefusal::MissingSession),
        SandboxStoreError::NotFound
    ));
    assert!(matches!(
        write_refusal(LegacyWriteRefusal::ParentConflict),
        SandboxStoreError::Conflict
    ));
}
