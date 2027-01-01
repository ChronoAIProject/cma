use super::retained_decisions::{agent, sandbox};
use cma_core_store::lifecycle_transaction::checkpoint_receipt::{
    CheckpointBeginReads, CheckpointChildRecords,
};
use cma_core_store::lifecycle_transaction::checkpoint_receipt_rules::{
    begins_checkpoint_capture, captured_agent_confirmed, captured_child_confirmed,
    receipt_database_matches, written_capture_fence, CapturedRecord,
};
use cma_core_store::{sandbox_transactions::ApplyError, CoreStore};
use layer2_core::profiles::{WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Sandbox, Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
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
    let child = |actual, stored| captured_child_confirmed(actual, 1, |l, r| l == r, stored, 4);
    assert!(child(1, Some(4)));
    assert!(!child(1, Some(5)));
    assert!(!child(1, None));
    assert!(!child(2, Some(4)));

    let agent = |actual, source: Result<u8, &'static str>, stored| {
        let read = std::cell::Cell::new(false);
        let confirmed = captured_agent_confirmed(
            actual,
            CapturedRecord {
                agent: 1,
                source: 9,
                fence: 4,
            },
            |l, r| l == r,
            || {
                read.set(true);
                source
            },
            |l, r| l == r,
            stored,
        );
        (confirmed, read.get())
    };
    assert_eq!(agent(1, Ok(9), Some(4)), (Ok(true), true));
    assert_eq!(agent(1, Ok(8), Some(4)), (Ok(false), true));
    assert_eq!(agent(1, Ok(9), Some(5)), (Ok(false), true));
    assert_eq!(agent(1, Ok(9), None), (Ok(false), true));
    assert_eq!(
        agent(1, Err("malformed"), Some(5)),
        (Err("malformed"), true)
    );
    // The log source of another Agent record is not read, so it cannot fail.
    assert_eq!(agent(2, Err("malformed"), Some(4)), (Ok(false), false));
    assert!(receipt_database_matches("cma", "cma"));
    assert!(!receipt_database_matches("cma", "other"));
}

pub(super) fn workspace() -> Workspace {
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

pub(super) fn capturing() -> Sandbox {
    let mut next = sandbox();
    next.lifecycle.checkpoint_capture = Some(
        serde_json::from_value(serde_json::json!({
            "capture_id": "capture",
            "started_at": NOW,
            "runtime": {
                "boot_id": "boot",
                "runtime_id": "runtime",
                "runtime_version": "image",
                "provision_generation": 1,
                "bound_at": NOW,
            },
            "checkpoint_epoch": 1,
            "phase": "capture",
            "work": { "ready_at": NOW, "next_fence": 1, "attempts": 0 },
        }))
        .unwrap(),
    );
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
