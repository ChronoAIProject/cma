//! The frozen format-2 carrier of recovery work, moved here with its codec.
use super::recovery_carrier_fixture as test_support;
use cma_core_store::agent_capacity_recovery::records::{self as carrier, encode, StoredRecovery};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::{
    agent_capacity_recovery::state::OriginalOpenReceipt,
    store::{AgentStartupReady, SandboxStoreError},
    Agent, AgentLogEntry,
};
use mongodb::bson::{self, Bson, Document};

fn decode(row: Document) -> Result<StoredRecovery, SandboxStoreError> {
    carrier::decode(row, &test_support::agent())
}

#[test]
fn capacity_recovery_carrier_roundtrips_only_the_versioned_bounded_binding() {
    let original = test_support::stored();
    let row = encode(&original).unwrap();
    assert_eq!(row.get_i64("format_version").unwrap(), 2);
    assert_eq!(decode(row.clone()).unwrap(), original);
    assert!(bson::serialize_to_vec(&row).unwrap().len() < 4096);
    // Hashes permit a later-head receipt read without copying the original input.
    let result = row.get_document("result").unwrap();
    assert_eq!(result.len(), 5);
    assert_eq!(result.get_binary_generic("agent_digest").unwrap().len(), 32);
    assert_eq!(result.get_binary_generic("logs_digest").unwrap().len(), 32);
}

#[test]
fn capacity_recovery_carrier_refuses_old_drafts_unknown_fields_and_oversized_rows() {
    let row = encode(&test_support::stored()).unwrap();
    for variant in 0..7 {
        let mut changed = row.clone();
        match variant {
            0 => {
                changed.insert("format_version", 1_i64);
            }
            1 => {
                changed.remove("result");
            }
            2 => {
                changed.insert("authority", true);
            }
            3 => {
                changed.insert("agent_id", "other");
            }
            4 => {
                changed.insert("padding", "x".repeat(32 * 1024));
            }
            5 => {
                changed
                    .get_document_mut("result")
                    .unwrap()
                    .insert("unexpected", true);
            }
            _ => {
                changed
                    .get_document_mut("result")
                    .unwrap()
                    .insert("through_seq", -1_i64);
            }
        }
        assert!(decode(changed).is_err(), "variant {variant}");
    }
}

#[test]
fn capacity_recovery_result_requires_original_identity_and_no_admission_events() {
    let work = test_support::work();
    let mut agent = test_support::agent();
    agent.creation_key.push_str("-replacement");
    assert!(StoredRecovery::new(&agent, work.clone(), &[], test_support::NOW).is_err());
    let agent = test_support::agent();
    let event = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: test_support::NOW.into(),
        kind: layer2_core::sandbox::AgentLogKind::StatusChanged {
            from: layer2_core::sandbox::AgentStatus::Failed,
            to: layer2_core::sandbox::AgentStatus::Ready,
        },
    };
    assert!(StoredRecovery::new(&agent, work, &[event], test_support::NOW).is_err());
}

#[test]
fn capacity_recovery_carrier_rejects_noncanonical_and_impossible_result_times() {
    for timestamp in [
        "2026-11-11T00:00:00+00:00",
        "2026-11-11T00:00:00.1Z",
        "2026-02-29T00:00:00Z",
        "2026-11-31T00:00:00Z",
        "2026-11-11T24:00:00Z",
    ] {
        let mut stored = test_support::stored();
        stored.result.published_at = timestamp.into();
        assert!(encode(&stored).is_err(), "encoded {timestamp}");
        let mut row = encode(&test_support::stored()).unwrap();
        row.get_document_mut("result")
            .unwrap()
            .insert("published_at", timestamp);
        assert!(decode(row).is_err(), "decoded {timestamp}");
    }
}

fn parent<'a>(row: &'a mut Document, path: &[&str]) -> &'a mut Document {
    let mut current = row;
    for part in path {
        current = current.get_document_mut(*part).unwrap();
    }
    current
}

#[test]
fn capacity_recovery_decode_refuses_missing_required_nullables() {
    for (path, key) in [
        (vec!["work"], "lease"),
        (vec!["work"], "completed_at"),
        (vec!["work", "target"], "active_turn"),
    ] {
        let mut row = encode(&test_support::stored()).unwrap();
        assert_eq!(parent(&mut row, &path).remove(key), Some(Bson::Null));
        assert!(decode(row).is_err(), "missing {path:?}.{key}");
    }
}

#[test]
fn capacity_recovery_decode_refuses_numeric_bson_normalization() {
    for (path, key, wrong) in [
        (vec!["work"], "revision", Bson::Int32(1)),
        (vec!["work"], "format_version", Bson::Int64(1)),
        (vec!["work"], "attempts", Bson::Int32(0)),
        (vec!["work"], "next_fence", Bson::Int32(3)),
        (vec!["work", "request"], "failure_seq", Bson::Int32(2)),
        (
            vec!["work", "target"],
            "conversation_generation",
            Bson::Int32(1),
        ),
        (vec!["work", "target"], "active_turn", Bson::Int32(1)),
        (vec!["result"], "agent_revision", Bson::Int32(2)),
        (vec!["result"], "through_seq", Bson::Int32(2)),
    ] {
        let mut row = encode(&test_support::stored()).unwrap();
        parent(&mut row, &path).insert(key, wrong);
        assert!(decode(row).is_err(), "normalized {path:?}.{key}");
    }
}

#[test]
fn capacity_recovery_decode_preserves_runtime_omission_and_rejects_null() {
    for key in ["boot_id", "provision_generation"] {
        let mut row = encode(&test_support::stored()).unwrap();
        let path = ["work", "target", "runtime"];
        parent(&mut row, &path).remove(key);
        assert!(decode(row.clone()).is_ok(), "allowed omission {key}");
        parent(&mut row, &path).insert(key, Bson::Null);
        assert!(decode(row).is_err(), "explicit null {key}");
    }
}

#[test]
fn capacity_recovery_decode_refuses_nested_extensions_and_oversize_fields() {
    for (path, key, wrong) in [
        (
            vec!["work", "target", "runtime"],
            "extra",
            Bson::Boolean(true),
        ),
        (
            vec!["work", "target", "runtime"],
            "boot_id",
            Bson::String("a".repeat(33)),
        ),
        (
            vec!["work", "target", "runtime"],
            "runtime_version",
            Bson::String("x".repeat(16_385)),
        ),
        (
            vec!["work", "target", "runtime"],
            "provision_generation",
            Bson::Int32(1),
        ),
        (
            vec!["work", "target", "original_open"],
            "step",
            Bson::String("publish_ready".into()),
        ),
    ] {
        let mut row = encode(&test_support::stored()).unwrap();
        parent(&mut row, &path).insert(key, wrong);
        assert!(decode(row).is_err(), "invalid {path:?}.{key}");
    }
}

fn numbered() -> (Agent, StoredRecovery) {
    let mut current = test_support::agent();
    let mut work = test_support::work();
    let effect_key = DeterministicKeyTree::new(current.id.as_str(), "start-agent", 4)
        .supervisor_operation_key("open_agent_complete")
        .as_str()
        .to_owned();
    let proof = AgentStartupReady {
        agent_id: current.id.clone(),
        worktree_branch: format!("cma/wt-1-{effect_key}"),
        worktree_path: "/home/cma/project/.worktrees/wt-1".into(),
        worktree_base_commit: "e".repeat(40),
        effect_key,
        open_request_sha256: "b".repeat(64),
        authority_fence: 5,
        runtime_generation: 1,
        conversation_id: work.target.conversation_id.clone(),
    };
    let open = OriginalOpenReceipt::from_startup(
        "start-agent".into(),
        4,
        &proof,
        test_support::NOW.into(),
    )
    .unwrap();
    current.work.original_open = Some(open.clone());
    work.target.original_open = open;
    let stored = StoredRecovery::new(&current, work, &[], test_support::NOW).unwrap();
    (current, stored)
}

#[test]
fn numbered_open_roundtrips_the_exact_publication_through_the_frozen_carrier() {
    let (agent, original) = numbered();
    let row = encode(&original).unwrap();
    let packed = row
        .get_document("work")
        .unwrap()
        .get_document("target")
        .unwrap()
        .get_document("original_open")
        .unwrap();
    assert_eq!(packed.len(), 4);
    assert!(!packed.contains_key("startup"));
    let stored = carrier::decode(row.clone(), &agent).unwrap();
    assert_eq!(stored, original);
    assert_eq!(
        encode(&stored).unwrap().to_vec().unwrap(),
        row.to_vec().unwrap()
    );
    assert_eq!(
        stored.result.digest(&stored.work).unwrap(),
        original.result.digest(&original.work).unwrap()
    );
    assert_eq!(
        stored.work.admission_identity().unwrap(),
        original.work.admission_identity().unwrap()
    );
}

#[test]
fn numbered_open_rejects_missing_mismatched_or_forged_current_evidence() {
    let (agent, original) = numbered();
    let row = encode(&original).unwrap();
    for case in 0..8 {
        let mut other = agent.clone();
        let receipt = other.work.original_open.as_mut().unwrap();
        match case {
            0 => other.work.original_open = None,
            1 => other.id = layer2_core::AgentId("another-agent".into()),
            2 => other.creation_key.push('x'),
            3 => other.creation_fingerprint = "b".repeat(64),
            4 => other.conversation.conversation_id = Some("other".into()),
            5 => receipt.request_sha256 = "c".repeat(64),
            6 => receipt.completed_at = "2026-11-10T00:00:00Z".into(),
            _ => receipt.operation_id = "d".repeat(64),
        }
        assert!(carrier::decode(row.clone(), &other).is_err(), "case {case}");
    }
    let mut forged = agent;
    let original = forged.work.original_open.take().unwrap();
    forged.work.original_open = Some(OriginalOpenReceipt::new(
        original.operation_id.clone(),
        original.request_sha256.clone(),
        original.completed_at.clone(),
    ));
    assert!(carrier::decode(row, &forged).is_err());
}
