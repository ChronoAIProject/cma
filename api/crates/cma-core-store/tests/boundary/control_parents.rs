//! The parents of an Agent control: what is read, when a Stop may run and what each write names.
use super::{
    agent_reuse_history::legacy_row,
    control_lineage::{lease, parents},
    mongo_peer::{found, Peer},
    retained_decisions, startup_open_codec,
};
use cma_core_store::{
    agent_control_lineage::{
        fence::{fence_lineage, rules::*, undispatched, workspace_permits_stop},
        matches_retained_runtime,
        snapshot::{
            load_control_snapshot, receipt_error, ControlSnapshot, LineageError, LineageReaders,
        },
    },
    agent_control_receipt::STOP_RECEIPT_FIELD,
    agent_restart_predecessor::read_control_receipts,
    work_schema::envelope::versions,
    workspaces::workspace_document,
    worktrees::worktree_document,
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    profiles::WorkspaceProfileRef,
    sandbox::{
        lifecycle::MajorOpKind,
        store::{
            AgentControlStoreError, AgentControlTarget, AgentRuntimeLineage, SandboxStoreError,
        },
        Agent, AgentOrigin, AgentStatus, Sandbox, SandboxOrigin, SandboxStatus, WorkspaceOrigin,
        WorkspaceStatus, WorktreeStatus,
    },
    WorkspaceProfileId,
};
use mongodb::bson::{deserialize_from_bson, doc, Bson, Document};

const PARENTS: [&str; 4] = ["agents", "worktrees", "workspaces", "sandboxes"];

fn read<T: serde::de::DeserializeOwned>(row: &Document) -> Result<T, SandboxStoreError> {
    deserialize_from_bson(row.get("record").cloned().unwrap_or(Bson::Null))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

/// A Sandbox with the operation that the store keeps in its own column.
fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    let mut sandbox: Sandbox = read(row)?;
    if let Some(lease) = row.get("op_lease") {
        let lease = deserialize_from_bson(lease.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        sandbox.hydrate_operation_lease(Some(lease));
    }
    Ok(sandbox)
}

pub(super) const READERS: LineageReaders = LineageReaders {
    agent: read::<Agent>,
    sandbox: read_sandbox,
};

/// The rows of one lineage in the order of their reads.
pub(super) fn rows(agent: &Agent, sandbox: &Sandbox) -> [Option<Document>; 4] {
    let (worktree, workspace) = parents();
    [
        Some(legacy_row(agent)),
        Some(worktree_document(&worktree).unwrap()),
        Some(workspace_document(&workspace).unwrap()),
        Some(doc! {"_id": sandbox.id.as_str(), "record": record_bson(sandbox).unwrap()}),
    ]
}

/// Load the lineage of a control from these rows and return the collections that were read.
async fn load(
    rows: [Option<Document>; 4],
    target: &AgentControlTarget,
    snapshot_read: bool,
) -> (Result<ControlSnapshot, LineageError>, Vec<String>) {
    let ids = ["agt_fixture", "wkt_fixture", "wks_fixture", "sbx_lifecycle"];
    let peer = Peer::start(move |command| {
        let name = command.get_str("find").ok()?;
        let index = PARENTS.iter().position(|parent| *parent == name)?;
        found(command, rows[index].clone().into_iter().collect())
    })
    .await;
    let start = peer.client.start_session().snapshot(snapshot_read);
    let mut session = start.await.unwrap();
    let store = peer.store();
    let result = load_control_snapshot(&store, READERS, target, &mut session, snapshot_read).await;
    let mut reads = Vec::new();
    for command in peer.sent() {
        let name = command.get_str("find").unwrap();
        let index = PARENTS.iter().position(|parent| *parent == name).unwrap();
        assert_eq!(
            command.get_document("filter").unwrap(),
            &doc! {"_id": ids[index]}
        );
        let concern = command.get_document("readConcern").ok();
        let level = concern.and_then(|concern| concern.get_str("level").ok());
        assert_eq!(level == Some("snapshot"), snapshot_read, "{name}");
        reads.push(name.to_owned());
    }
    (result, reads)
}

/// The text of a refusal that names damaged records.
fn damaged(error: LineageError) -> String {
    match error {
        LineageError::Domain(AgentControlStoreError::Corrupt(detail)) => detail,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_control_reads_its_agent_and_then_every_parent() {
    let (agent, sandbox) = (retained_decisions::agent(), retained_decisions::sandbox());
    let target = AgentControlTarget::from(&agent);
    for snapshot_read in [true, false] {
        let rows = rows(&agent, &sandbox);
        let row = rows[0].clone().unwrap();
        let (snapshot, reads) = load(rows, &target, snapshot_read).await;
        let snapshot = snapshot.unwrap();
        assert_eq!(reads, PARENTS);
        let (worktree, workspace) = parents();
        assert!(snapshot.row == row && snapshot.agent == agent && snapshot.sandbox == sandbox);
        assert!(snapshot.worktree == worktree && snapshot.workspace == workspace);
        assert!(snapshot.receipts.stop.is_none() && snapshot.receipts.delete.is_none());
    }
    let mut other = target.clone();
    other.worktree_id.0 = "wkt_other".into();
    let (refused, reads) = load(rows(&agent, &sandbox), &other, true).await;
    assert!(matches!(
        refused,
        Err(LineageError::Domain(AgentControlStoreError::Conflict))
    ));
    assert_eq!(reads, PARENTS[..1]);

    for snapshot_read in [true, false] {
        // Even when both the receipts and parent rows are unusable, a foreign
        // target is refused before the receipts are decoded.
        let mut damaged = rows(&agent, &sandbox);
        damaged[0].as_mut().unwrap().insert(STOP_RECEIPT_FIELD, 7);
        damaged[1] = None;
        let (refused, reads) = load(damaged.clone(), &other, snapshot_read).await;
        assert!(matches!(
            refused,
            Err(LineageError::Domain(AgentControlStoreError::Conflict))
        ));
        assert_eq!(reads, PARENTS[..1]);

        // For the right target, damaged receipts win over the missing Worktree.
        let (refused, reads) = load(damaged, &target, snapshot_read).await;
        assert!(matches!(refused, Err(LineageError::ReceiptCorrupt(_))));
        assert_eq!(reads, PARENTS[..1]);
    }
}

#[tokio::test]
async fn a_missing_or_unreadable_parent_refuses_the_control() {
    let (agent, sandbox) = (retained_decisions::agent(), retained_decisions::sandbox());
    let target = AgentControlTarget::from(&agent);
    for (index, missing) in [
        "",
        "agent worktree is missing",
        "agent workspace is missing",
        "agent sandbox is missing",
    ]
    .into_iter()
    .enumerate()
    {
        let mut without = rows(&agent, &sandbox);
        without[index] = None;
        let (refused, reads) = load(without, &target, true).await;
        assert_eq!(reads, PARENTS[..=index]);
        let refused = refused.err().unwrap();
        if index == 0 {
            assert!(matches!(
                refused,
                LineageError::Domain(AgentControlStoreError::NotFound)
            ));
        } else {
            assert_eq!(damaged(refused), missing);
        }
        let mut unreadable = rows(&agent, &sandbox);
        unreadable[index] = Some(doc! {"_id": "unreadable"});
        let (refused, reads) = load(unreadable, &target, true).await;
        assert_eq!(reads, PARENTS[..=index]);
        assert_ne!(damaged(refused.err().unwrap()), missing);
    }
    let mut foreign = sandbox.clone();
    foreign.owner.0 = "other".into();
    let (refused, reads) = load(rows(&agent, &foreign), &target, true).await;
    assert_eq!(
        damaged(refused.err().unwrap()),
        "agent lineage does not match its parents"
    );
    assert_eq!(reads, PARENTS);
}

/// Every refusal of an Agent control.
pub(super) fn every_control_error() -> [AgentControlStoreError; 12] {
    [
        AgentControlStoreError::NotFound,
        AgentControlStoreError::StatusConflict {
            status: AgentStatus::Paused,
        },
        AgentControlStoreError::WorkConflict {
            op_kind: MajorOpKind::StopAgent,
        },
        AgentControlStoreError::StopReasonConflict,
        AgentControlStoreError::Conflict,
        AgentControlStoreError::RestartEvidenceRequired,
        AgentControlStoreError::RestartTurnUnsettled,
        AgentControlStoreError::WorktreeRecoveryConflict,
        AgentControlStoreError::LimitReached { limit: 4, live: 3 },
        AgentControlStoreError::Corrupt("receipt".into()),
        AgentControlStoreError::Unavailable("database".into()),
        AgentControlStoreError::CreditRestricted,
    ]
}

#[tokio::test]
async fn only_unusable_receipts_are_told_apart() {
    for (index, error) in every_control_error().into_iter().enumerate() {
        // A new variant has to be named here and in the table.
        let position = match &error {
            AgentControlStoreError::NotFound => 0,
            AgentControlStoreError::StatusConflict { .. } => 1,
            AgentControlStoreError::WorkConflict { .. } => 2,
            AgentControlStoreError::StopReasonConflict => 3,
            AgentControlStoreError::Conflict => 4,
            AgentControlStoreError::RestartEvidenceRequired => 5,
            AgentControlStoreError::RestartTurnUnsettled => 6,
            AgentControlStoreError::WorktreeRecoveryConflict => 7,
            AgentControlStoreError::LimitReached { .. } => 8,
            AgentControlStoreError::Corrupt(_) => 9,
            AgentControlStoreError::Unavailable(_) => 10,
            AgentControlStoreError::CreditRestricted => 11,
        };
        assert_eq!(position, index);
        match receipt_error(error.clone()) {
            LineageError::ReceiptCorrupt(detail) => {
                assert!(index == 9 && detail == "receipt");
            }
            LineageError::Domain(kept) => assert!(index != 9 && kept == error),
            LineageError::Driver(error) => panic!("{error}"),
        }
    }
    let (agent, sandbox) = (retained_decisions::agent(), retained_decisions::sandbox());
    let mut unusable = rows(&agent, &sandbox);
    unusable[0].as_mut().unwrap().insert(STOP_RECEIPT_FIELD, 7);
    let (refused, reads) = load(unusable, &AgentControlTarget::from(&agent), true).await;
    assert!(matches!(refused, Err(LineageError::ReceiptCorrupt(_))));
    assert_eq!(reads, PARENTS[..1]);
}

/// A lineage that one lifecycle operation has created and whose Agent never opened.
fn fresh() -> ControlSnapshot {
    let (mut agent, mut sandbox) = (retained_decisions::agent(), retained_decisions::sandbox());
    let (worktree, mut workspace) = parents();
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: "create".into(),
    };
    agent.conversation.runtime_generation = None;
    agent.ready_at = None;
    sandbox.origin = SandboxOrigin::Lifecycle {
        operation_id: "create".into(),
    };
    sandbox.status = SandboxStatus::Provisioning;
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 1 };
    let profile =
        WorkspaceProfileRef::new(workspace.profile.id.clone(), workspace.profile.revision);
    let other = WorkspaceProfileRef::new(WorkspaceProfileId("wsp_other".into()), 1);
    sandbox.profile.content.workspace_profiles = vec![other, profile];
    let row = doc! {"record": {"work": {"receipts": [], "cleanup_debt": []}}};
    let receipts = read_control_receipts(&row, &agent).unwrap();
    ControlSnapshot {
        row,
        agent,
        receipts,
        worktree,
        workspace,
        sandbox,
    }
}

#[test]
fn only_a_new_lineage_of_one_operation_was_never_dispatched() {
    assert!(undispatched(&fresh()));
    for origin in [
        AgentOrigin::Manual,
        AgentOrigin::Lifecycle {
            operation_id: "other".into(),
        },
        AgentOrigin::WorkspaceProfile { index: 1 },
        AgentOrigin::Trigger {
            trigger_id: "create".into(),
            launch_id: "create".into(),
        },
    ] {
        let mut other = fresh();
        other.agent.origin = origin;
        assert!(!undispatched(&other));
    }
    for origin in [
        SandboxOrigin::Manual,
        SandboxOrigin::Trigger {
            launch_id: "create".into(),
        },
        SandboxOrigin::Lifecycle {
            operation_id: "other".into(),
        },
    ] {
        let mut other = fresh();
        other.sandbox.origin = origin;
        assert!(!undispatched(&other));
    }
    for (origin, expected) in [
        (WorkspaceOrigin::Manual, false),
        (WorkspaceOrigin::SandboxProfile { index: 0 }, false),
        (WorkspaceOrigin::SandboxProfile { index: 1 }, true),
        (WorkspaceOrigin::SandboxProfile { index: 2 }, false),
        (
            WorkspaceOrigin::Trigger {
                launch_id: "create".into(),
            },
            false,
        ),
        (
            WorkspaceOrigin::Lifecycle {
                operation_id: "create".into(),
            },
            false,
        ),
    ] {
        let mut other = fresh();
        other.workspace.origin = origin;
        assert_eq!(undispatched(&other), expected);
    }
    for (status, expected) in [
        (SandboxStatus::Provisioning, true),
        (SandboxStatus::Active, true),
        (SandboxStatus::Pausing, false),
        (SandboxStatus::Paused, false),
        (SandboxStatus::Reviving, false),
        (SandboxStatus::Rotating, false),
        (SandboxStatus::Retiring, false),
        (SandboxStatus::Failed, false),
        (SandboxStatus::Retired, false),
    ] {
        let mut other = fresh();
        other.sandbox.status = status;
        assert_eq!(undispatched(&other), expected, "{status:?}");
    }
    for (status, expected) in [
        (WorktreeStatus::Creating, true),
        (WorktreeStatus::Ready, false),
        (WorktreeStatus::Failed, true),
        (WorktreeStatus::Removing, false),
        (WorktreeStatus::Removed, false),
    ] {
        let mut other = fresh();
        other.worktree.status = status;
        assert_eq!(undispatched(&other), expected, "{status:?}");
    }
    let mut opened = fresh();
    opened.row = doc! {"record": {"work": {"receipts": [1], "cleanup_debt": []}}};
    assert!(!undispatched(&opened));
}

const WORKSPACES: [WorkspaceStatus; 5] = [
    WorkspaceStatus::Preparing,
    WorkspaceStatus::Ready,
    WorkspaceStatus::Removing,
    WorkspaceStatus::Failed,
    WorkspaceStatus::Removed,
];

#[test]
fn a_workspace_permits_a_stop_by_its_status() {
    for status in WORKSPACES {
        for (local_claim, new) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut snapshot = fresh();
            snapshot.workspace.status = status;
            if !new {
                snapshot.worktree.status = WorktreeStatus::Ready;
            }
            let expected = match status {
                WorkspaceStatus::Ready | WorkspaceStatus::Removing => true,
                WorkspaceStatus::Preparing => local_claim && new,
                WorkspaceStatus::Failed | WorkspaceStatus::Removed => false,
            };
            assert_eq!(workspace_permits_stop(&snapshot, local_claim), expected);
            assert_eq!(stop_permitted(status, local_claim, new), expected);
        }
    }
}

/// Hold the parents, let the write with this number match nothing, and return every write.
async fn fence(
    snapshot: &ControlSnapshot,
    purpose: FencePurpose,
    changed: Option<usize>,
) -> (Result<(), LineageError>, Vec<(String, Document)>) {
    let peer = Peer::start(move |command| {
        let name = command.get_str("update").ok()?;
        let index = PARENTS[1..].iter().position(|parent| *parent == name)?;
        (changed == Some(index)).then(|| doc! {"ok": 1, "n": 0_i32, "nModified": 0_i32})
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let store = peer.store();
    let result = fence_lineage(&store, snapshot, "delete-one", purpose, &mut session).await;
    let writes = peer.sent().into_iter().map(|command| {
        let name = command.get_str("update").unwrap().to_owned();
        let updates = command.get_array("updates").unwrap();
        assert_eq!(updates.len(), 1);
        let update = updates[0].as_document().unwrap();
        assert_eq!(
            update.get_document("u").unwrap(),
            &doc! {
                "$set": {"last_agent_control_operation": "delete-one"},
                "$inc": {"agent_control_write_sequence": 1_i64},
            }
        );
        assert!(!update.get_bool("multi").unwrap_or(false));
        (name, update.get_document("q").unwrap().clone())
    });
    (result, writes.collect())
}

fn refused(result: Result<(), LineageError>) -> bool {
    matches!(
        result,
        Err(LineageError::Domain(AgentControlStoreError::Conflict))
    )
}

#[tokio::test]
async fn each_purpose_names_what_its_parents_must_show() {
    let absent = || doc! {"$exists": false};
    for purpose in [
        FencePurpose::Control,
        FencePurpose::Claim,
        FencePurpose::Restart,
    ] {
        for kind in [
            None,
            Some(MajorOpKind::StopAgent),
            Some(MajorOpKind::DeleteAgent),
        ] {
            for status in WORKSPACES {
                let mut snapshot = fresh();
                (snapshot.worktree.revision, snapshot.workspace.revision) = (11, 12);
                (snapshot.sandbox.revision, snapshot.workspace.status) = (13, status);
                snapshot.agent.hydrate_operation_lease(kind.map(lease));
                let stopping = kind == Some(MajorOpKind::StopAgent);
                let restart = purpose == FencePurpose::Restart;
                let permitted = match status {
                    WorkspaceStatus::Ready | WorkspaceStatus::Removing => true,
                    WorkspaceStatus::Preparing => purpose == FencePurpose::Claim,
                    WorkspaceStatus::Failed | WorkspaceStatus::Removed => false,
                };
                let guard = parent_guard(purpose, stopping, status, true);
                let (result, writes) = fence(&snapshot, purpose, None).await;
                if stopping && !permitted {
                    assert!(refused(result) && writes.is_empty() && guard.is_none());
                    continue;
                }
                result.unwrap();
                assert_eq!(
                    guard,
                    Some(ParentGuard {
                        names_status: stopping,
                        needs_active: restart,
                    })
                );
                let worktree = doc! {
                    "_id": "wkt_fixture", "document_schema_version": 1_i64, "revision": 11_i64,
                    "workspace_id": "wks_fixture", "sandbox_id": "sbx_lifecycle",
                    "owner": "owner", "record.agent_id": "agt_fixture",
                };
                let mut workspace = doc! {
                    "_id": "wks_fixture", "document_schema_version": versions(),
                    "revision": 12_i64, "sandbox_id": "sbx_lifecycle", "owner": "owner",
                };
                let mut sandbox = doc! {
                    "_id": "sbx_lifecycle", "document_schema_version": versions(),
                    "revision": 13_i64, "owner": "owner", "ledger_maintenance": absent(),
                };
                if stopping {
                    workspace.insert("status", status.as_str());
                }
                if restart {
                    for parent in [&mut workspace, &mut sandbox] {
                        parent.insert("channel_reuse_cleanup_execution", absent());
                        parent.insert("owned_workspace_cleanup_admission_v1", absent());
                    }
                    sandbox.insert("native_retirement_action_v1", absent());
                }
                let expected = [worktree, workspace, sandbox];
                let names = PARENTS[1..].iter().map(ToString::to_string);
                assert_eq!(writes, names.zip(expected).collect::<Vec<_>>());
            }
        }
    }
}

#[tokio::test]
async fn a_changed_parent_ends_the_writes() {
    for changed in 0..3 {
        let (result, writes) = fence(&fresh(), FencePurpose::Control, Some(changed)).await;
        assert!(refused(result));
        let names: Vec<_> = writes.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, PARENTS[1..=changed + 1]);
    }
}

#[tokio::test]
async fn a_revision_beyond_the_stored_number_refuses_the_control() {
    let revisions: [fn(&mut ControlSnapshot) -> &mut u64; 3] = [
        |snapshot| &mut snapshot.worktree.revision,
        |snapshot| &mut snapshot.workspace.revision,
        |snapshot| &mut snapshot.sandbox.revision,
    ];
    for (written, revision) in revisions.into_iter().enumerate() {
        let mut snapshot = fresh();
        *revision(&mut snapshot) = i64::MAX as u64 + 1;
        let (result, writes) = fence(&snapshot, FencePurpose::Control, None).await;
        assert!(refused(result));
        assert_eq!(writes.len(), written);
    }
}

#[test]
fn a_recorded_runtime_is_known_by_all_its_parts() {
    let sandbox = startup_open_codec::claim().sandbox;
    let runtime = sandbox.runtime.as_ref().unwrap();
    let home = sandbox.lifecycle.home.as_ref().unwrap();
    let recorded = AgentRuntimeLineage {
        sandbox_id: sandbox.id.clone(),
        generation: runtime.provision_generation.unwrap(),
        home_identity: home.attachment().unwrap().identity().unwrap(),
        boot_id: runtime.boot_id.clone().unwrap(),
    };
    assert!(matches_retained_runtime(&sandbox, &recorded));
    let others: [fn(&mut AgentRuntimeLineage); 4] = [
        |runtime| runtime.sandbox_id.0 = "sbx_other".into(),
        |runtime| runtime.generation += 1,
        |runtime| runtime.home_identity.push('0'),
        |runtime| runtime.boot_id.push('0'),
    ];
    for change in others {
        let mut other = recorded.clone();
        change(&mut other);
        assert!(!matches_retained_runtime(&sandbox, &other));
    }
    let presents: [fn(&mut Sandbox); 4] = [
        |sandbox| sandbox.runtime = None,
        |sandbox| sandbox.runtime.as_mut().unwrap().provision_generation = None,
        |sandbox| sandbox.runtime.as_mut().unwrap().boot_id = None,
        |sandbox| sandbox.lifecycle.home = None,
    ];
    for change in presents {
        let mut other = sandbox.clone();
        change(&mut other);
        assert!(!matches_retained_runtime(&other, &recorded));
    }
}

/// The Workspace of these tests is one that a Stop may meet in every status.
#[test]
fn every_workspace_status_is_tested() {
    for status in WORKSPACES {
        let position = match status {
            WorkspaceStatus::Preparing => 0,
            WorkspaceStatus::Ready => 1,
            WorkspaceStatus::Removing => 2,
            WorkspaceStatus::Failed => 3,
            WorkspaceStatus::Removed => 4,
        };
        assert_eq!(WORKSPACES[position], status);
    }
}
