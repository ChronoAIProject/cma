use super::agent_log_legacy_proof::agent_at;
use cma_core_store::{
    agent_admission_integrity::initial_integrity,
    agent_log_codec::log_document,
    agent_log_storage::{metadata::hash_raw, parse_integrity, INTEGRITY_FIELD},
};
use layer2_core::{
    ids::WorktreeId,
    sandbox::{
        store::{AgentCreation, SandboxStoreError},
        AgentLogEntry, AgentLogKind, Worktree, WorktreeStatus,
    },
};
use mongodb::bson::{doc, RawDocumentBuf};

pub(super) fn creation(seq: u64) -> AgentCreation {
    let mut agent = agent_at(1);
    agent.revision = 7;
    // Its log has not opened a conversation yet.
    agent.conversation.runtime_generation = None;
    AgentCreation {
        worktree: Worktree {
            id: agent.worktree_id.clone(),
            workspace_id: agent.workspace_id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            owner: agent.owner.clone(),
            name: "fixture".into(),
            path: "/workspace/fixture".into(),
            branch: "fixture".into(),
            base_commit: "b".repeat(40),
            status: WorktreeStatus::Creating,
            agent_id: Some(agent.id.clone()),
            revision: 1,
        },
        initial_log: AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: "2026-12-31T00:00:00Z".into(),
            kind: AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.worktree_id.clone(),
            },
        },
        agent,
    }
}

#[test]
fn the_creation_entry_is_the_whole_first_log() {
    let created = creation(1);
    let prepared = initial_integrity(&created).unwrap();
    let raw = RawDocumentBuf::try_from(&log_document(&created.initial_log).unwrap()).unwrap();
    let row = doc! { INTEGRITY_FIELD: prepared.integrity };
    let proof = parse_integrity(&row).unwrap().unwrap();
    assert_eq!((proof.head_seq, proof.entry_count), (1, 1));
    assert_eq!(proof.encoded_bytes, raw.as_bytes().len());
    assert_eq!(proof.head_hash, hash_raw(raw.as_bytes()));
    assert_eq!(proof.bound_agent_revision, 7);
    assert_eq!(prepared.documents, [raw]);
}

#[test]
fn a_later_entry_cannot_start_a_log() {
    assert_eq!(
        initial_integrity(&creation(2)).err(),
        Some(SandboxStoreError::SequenceConflict)
    );
}

#[test]
fn a_creation_in_another_worktree_leaves_no_valid_checkpoint() {
    let valid = |created: &AgentCreation| {
        let row = doc! { INTEGRITY_FIELD: initial_integrity(created).unwrap().integrity };
        let stored = row.get_document(INTEGRITY_FIELD).unwrap();
        stored
            .get_document("semantic_checkpoint_v1")
            .unwrap()
            .get_bool("valid")
            .unwrap()
    };
    let mut created = creation(1);
    assert!(valid(&created));
    created.initial_log.kind = AgentLogKind::Created {
        workspace_id: created.agent.workspace_id.clone(),
        worktree_id: WorktreeId("wkt_other".into()),
    };
    assert!(!valid(&created));
}
