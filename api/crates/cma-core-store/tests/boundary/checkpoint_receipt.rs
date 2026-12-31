use super::retained_decisions::{agent, sandbox};
use cma_core_store::lifecycle_transaction::checkpoint_receipt::{
    CheckpointBeginReads, CheckpointChildRecords,
};
use cma_core_store::lifecycle_transaction::checkpoint_receipt_rules::{
    begins_checkpoint_capture, captured_child_confirmed, receipt_database_matches,
    written_capture_fence,
};
use cma_core_store::{sandbox_transactions::ApplyError, CoreStore};
use cma_sandbox_domain::checkpoint_capture_records::CheckpointCaptureWork;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxCheckpointCapture, SandboxCheckpointCapturePhase, Workspace,
    WorkspaceLocation, WorkspaceOrigin, WorkspaceProfileContent, WorkspaceProfileSnapshot,
    WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
};
use layer2_core::{SandboxId, WorkspaceId, WorkspaceProfileId};
use mongodb::bson::{doc, Bson, Document};
use mongodb::Collection;
use std::collections::VecDeque;

const NOW: &str = "2026-09-05T00:30:01Z";

#[test]
fn only_the_begin_of_a_capture_records_children() {
    for (capturing, next_captures, begins) in [
        (false, true, true),
        (true, true, false),
        (true, false, false),
        (false, false, false),
    ] {
        assert_eq!(begins_checkpoint_capture(capturing, next_captures), begins);
    }
}

#[test]
fn only_a_positive_fence_was_written_by_this_begin() {
    for (stored, fence) in [
        (Some(1), Some(1)),
        (Some(i64::MAX), Some(i64::MAX)),
        (Some(0), None),
        (Some(-1), None),
        (None, None),
    ] {
        assert_eq!(written_capture_fence(stored), fence);
    }
}

#[test]
fn a_child_is_confirmed_only_under_its_recorded_fence() {
    assert!(captured_child_confirmed(true, Some(4), 4));
    assert!(!captured_child_confirmed(true, Some(5), 4));
    assert!(!captured_child_confirmed(true, None, 4));
    assert!(!captured_child_confirmed(false, Some(4), 4));
    assert!(receipt_database_matches("cma", "cma"));
    assert!(!receipt_database_matches("cma", "other"));
}

fn workspace() -> Workspace {
    let parent = sandbox();
    Workspace {
        id: WorkspaceId("wks_fixture".into()),
        sandbox_id: parent.id,
        owner: parent.owner,
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_fixture".into()),
            revision: 2,
            digest: "b".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "fixture".into(),
                },
                name: "fixture".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "fixture".into(),
        path: "/home/cma/fixture".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 2,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

fn capturing() -> Sandbox {
    let mut next = sandbox();
    next.lifecycle.checkpoint_capture = Some(SandboxCheckpointCapture {
        capture_id: "capture".into(),
        started_at: NOW.into(),
        runtime: RuntimeBinding {
            boot_id: Some("boot".into()),
            runtime_id: "runtime".into(),
            runtime_version: "image".into(),
            provision_generation: Some(1),
            bound_at: NOW.into(),
        },
        checkpoint_epoch: 1,
        phase: SandboxCheckpointCapturePhase::Capture,
        work: CheckpointCaptureWork {
            ready_at: NOW.into(),
            next_fence: 1,
            attempts: 0,
            lease: None,
        },
    });
    next
}

/// Answers the reads in the order in which the capture must ask for them.
struct BeginReads {
    rows: VecDeque<(&'static str, &'static str, Option<Document>)>,
    asked: Vec<String>,
}

impl CheckpointBeginReads for BeginReads {
    async fn read_row(
        &mut self,
        collection: &Collection<Document>,
        id: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        let (name, expected, row) = self.rows.pop_front().expect("unexpected row read");
        assert_eq!((collection.name(), id), (name, expected));
        self.asked.push(format!("{name}/{id}"));
        Ok(row)
    }

    async fn read_workspaces(&mut self, sandbox: &SandboxId) -> Result<Vec<Workspace>, ApplyError> {
        self.asked.push(format!("children of {sandbox}"));
        Ok(vec![workspace()])
    }
}

fn records() -> CheckpointChildRecords {
    CheckpointChildRecords {
        agent: |row| match row.get("unreadable") {
            Some(_) => Err(SandboxStoreError::Corrupt("unreadable Agent".into())),
            None => Ok(agent()),
        },
        workspace: |_| Ok(workspace()),
    }
}

fn child(fence: impl Into<Bson>) -> Option<Document> {
    Some(doc! {"document_schema_version": 1_i64, "checkpoint_capture_fence": fence.into()})
}

async fn capture(
    rows: Vec<(&'static str, &'static str, Option<Document>)>,
    current: &Sandbox,
    next: &Sandbox,
) -> (Result<bool, ApplyError>, Vec<String>) {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .unwrap();
    let store = CoreStore::new(client.database("checkpoint_receipt_fixture"));
    let mut reads = BeginReads {
        rows: rows.into(),
        asked: Vec::new(),
    };
    let result = store
        .capture_checkpoint_children(records(), &mut reads, current, next, &[agent()])
        .await
        .map(|children| children.is_some());
    assert!(reads.rows.is_empty() || result.is_err());
    (result, reads.asked)
}

#[tokio::test]
async fn a_begin_reads_agents_before_the_workspace_set() {
    let (recorded, asked) = capture(
        vec![
            ("agents", "agt_fixture", child(1_i64)),
            ("workspaces", "wks_fixture", child(3_i64)),
        ],
        &sandbox(),
        &capturing(),
    )
    .await;
    assert!(recorded.unwrap());
    assert_eq!(
        asked,
        [
            "agents/agt_fixture",
            "children of sbx_lifecycle",
            "workspaces/wks_fixture"
        ]
    );

    for (current, next) in [(capturing(), capturing()), (sandbox(), sandbox())] {
        let (recorded, asked) = capture(vec![], &current, &next).await;
        assert!(!recorded.unwrap());
        assert!(asked.is_empty());
    }
}

#[tokio::test]
async fn a_child_without_this_begins_fence_is_refused() {
    let conflict = |result: Result<bool, ApplyError>| {
        assert!(matches!(
            result,
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    };
    for row in [None, child(0_i64), child(1_i32)] {
        let (result, asked) = capture(
            vec![("agents", "agt_fixture", row)],
            &sandbox(),
            &capturing(),
        )
        .await;
        conflict(result);
        assert_eq!(asked, ["agents/agt_fixture"]);
    }
    for row in [None, child(0_i64), child("1")] {
        let rows = vec![
            ("agents", "agt_fixture", child(1_i64)),
            ("workspaces", "wks_fixture", row),
        ];
        conflict(capture(rows, &sandbox(), &capturing()).await.0);
    }

    // The decode error wins over the missing fence of the same row.
    let unreadable = Some(doc! {"unreadable": true});
    let (result, _) = capture(
        vec![("agents", "agt_fixture", unreadable)],
        &sandbox(),
        &capturing(),
    )
    .await;
    assert!(matches!(
        result,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
}
