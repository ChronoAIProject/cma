use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        reads::metadata::{
            validate_unsealed_creation_row, validate_unsealed_creation_with, CreationReader,
        },
        TransactionLogError,
    },
};
use layer2_core::{
    ids::{AgentId, WorkspaceId, WorktreeId},
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{doc, Document};

#[test]
fn creation_metadata_returns_exact_bson_size_only_for_the_original_source() {
    let agent = super::retained_decisions::agent();
    let exact = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 1,
        appended_at: "2026-09-05T00:00:01Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    };
    let row = log_document(&exact).unwrap();
    assert_eq!(
        validate_unsealed_creation_row(&agent, &row).unwrap(),
        row.to_vec().unwrap().len()
    );

    for invalid in [
        AgentLogEntry {
            agent_id: AgentId("agt_other".into()),
            ..exact.clone()
        },
        AgentLogEntry {
            seq: 2,
            ..exact.clone()
        },
        AgentLogEntry {
            kind: AgentLogKind::Created {
                workspace_id: WorkspaceId("wks_other".into()),
                worktree_id: agent.creation_worktree_id().clone(),
            },
            ..exact.clone()
        },
        AgentLogEntry {
            kind: AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: WorktreeId("wkt_replacement".into()),
            },
            ..exact.clone()
        },
        AgentLogEntry {
            kind: AgentLogKind::Deleted,
            ..exact
        },
    ] {
        let row = log_document(&invalid).unwrap();
        assert!(matches!(
            validate_unsealed_creation_row(&agent, &row),
            Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
        ));
    }
}

#[derive(Debug, PartialEq)]
enum Call {
    Read(Vec<u8>),
    Bytes(usize),
    Complete,
}

#[derive(Default)]
struct RecordedCreation {
    row: Option<Document>,
    calls: Vec<Call>,
}

impl CreationReader for RecordedCreation {
    async fn read(&mut self, filter: Document) -> Result<Option<Document>, TransactionLogError> {
        self.calls.push(Call::Read(filter.to_vec().unwrap()));
        Ok(self.row.take())
    }

    fn document(&mut self, bytes: usize) {
        self.calls.push(Call::Bytes(bytes));
    }

    fn complete(&mut self) {
        self.calls.push(Call::Complete);
    }
}

#[tokio::test]
async fn creation_read_records_size_after_validating_the_exact_row() {
    let agent = super::retained_decisions::agent();
    let exact = log_document(&AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 1,
        appended_at: "2026-09-05T00:00:01Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    })
    .unwrap();
    let bytes = exact.to_vec().unwrap().len();
    let filter = doc! {"agent_id": "agt_fixture", "seq": 1_i64}
        .to_vec()
        .unwrap();
    let mut found = RecordedCreation {
        row: Some(exact.clone()),
        ..Default::default()
    };
    validate_unsealed_creation_with(&mut found, &agent)
        .await
        .unwrap();
    assert_eq!(
        found.calls,
        [
            Call::Read(filter.clone()),
            Call::Bytes(bytes),
            Call::Complete
        ]
    );

    let mut wrong = exact;
    wrong.insert("agent_id", "agt_other");
    for row in [None, Some(wrong)] {
        let mut rejected = RecordedCreation {
            row,
            ..Default::default()
        };
        assert!(matches!(
            validate_unsealed_creation_with(&mut rejected, &agent).await,
            Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
        ));
        assert_eq!(rejected.calls, [Call::Read(filter.clone())]);
    }
}
