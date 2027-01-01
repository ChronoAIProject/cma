use cma_core_store::workspaces::rules::*;
use cma_sandbox_domain::status::WorkspaceStatus;

const STATUSES: [WorkspaceStatus; 5] = [
    WorkspaceStatus::Preparing,
    WorkspaceStatus::Ready,
    WorkspaceStatus::Removing,
    WorkspaceStatus::Failed,
    WorkspaceStatus::Removed,
];

#[test]
fn workspace_rules_keep_every_column_and_save_route() {
    for status in STATUSES {
        for (class, discarded) in [
            (None, false),
            (Some("prepare_failed"), false),
            (Some("discarded"), true),
        ] {
            let release = name_release(None, status, class, "discarded", "work");
            let expected = (status == WorkspaceStatus::Failed && discarded).then_some("work");
            assert_eq!(release, expected);
            let removed = name_release(Some("removed"), status, class, "discarded", "work");
            assert_eq!(removed, Some("removed"));
        }
    }
    for (origin, name) in [
        (OriginKind::Manual, "manual"),
        (OriginKind::Profile, "sandbox_profile"),
        (OriginKind::Trigger, "trigger"),
        (OriginKind::Lifecycle, "lifecycle"),
    ] {
        assert_eq!(origin_name(origin), name);
    }

    let value = WorkspaceTexts {
        id: "id",
        sandbox: "sandbox",
        owner: "owner",
        name: "name",
        origin: "origin",
        status: "status",
        ready_at: "ready",
    };
    let stored = WorkspaceTexts {
        id: Some("id"),
        sandbox: Some("sandbox"),
        owner: Some("owner"),
        name: Some("name"),
        origin: Some("origin"),
        status: Some("status"),
        ready_at: Some("ready"),
    };
    assert!(workspace_texts_agree(stored, value));
    for other in [None, Some("other"), Some("")] {
        for changed in [
            WorkspaceTexts {
                id: other,
                ..stored
            },
            WorkspaceTexts {
                sandbox: other,
                ..stored
            },
            WorkspaceTexts {
                owner: other,
                ..stored
            },
            WorkspaceTexts {
                name: other,
                ..stored
            },
            WorkspaceTexts {
                origin: other,
                ..stored
            },
            WorkspaceTexts {
                status: other,
                ..stored
            },
            WorkspaceTexts {
                ready_at: other,
                ..stored
            },
        ] {
            assert!(!workspace_texts_agree(changed, value), "{changed:?}");
        }
    }

    for may_be_absent in [false, true] {
        for (stored, for_text, for_none) in [
            (StoredColumn::Absent, false, may_be_absent),
            (StoredColumn::Null, false, true),
            (StoredColumn::Value("text"), true, false),
            (StoredColumn::Value("other"), false, false),
            (StoredColumn::Other, false, false),
        ] {
            assert_eq!(
                optional_text_agrees(stored, Some("text"), may_be_absent),
                for_text
            );
            assert_eq!(optional_text_agrees(stored, None, may_be_absent), for_none);
        }
    }
    for (stored, for_index, for_none, for_shard) in [
        (StoredColumn::Absent, false, false, true),
        (StoredColumn::Null, false, true, false),
        (StoredColumn::Value(7), true, false, true),
        (StoredColumn::Value(8), false, false, false),
        (StoredColumn::Value(-7), false, false, false),
        (StoredColumn::Value(65_543), false, false, false),
        (StoredColumn::Other, false, false, false),
    ] {
        assert_eq!(origin_index_agrees(stored, Some(7)), for_index);
        assert_eq!(origin_index_agrees(stored, None), for_none);
        assert_eq!(workspace_shard_agrees(stored, 7), for_shard);
    }

    let value = WorkspaceCounters {
        next_worktree: 3,
        revision: 5,
        pending: true,
    };
    let stored = WorkspaceCounters {
        next_worktree: Some(3),
        revision: Some(5),
        pending: Some(true),
    };
    assert!(workspace_counters_agree(stored, value));
    for changed in [
        WorkspaceCounters {
            next_worktree: None,
            ..stored
        },
        WorkspaceCounters {
            next_worktree: Some(4),
            ..stored
        },
        WorkspaceCounters {
            revision: None,
            ..stored
        },
        WorkspaceCounters {
            revision: Some(6),
            ..stored
        },
        WorkspaceCounters {
            pending: None,
            ..stored
        },
        WorkspaceCounters {
            pending: Some(false),
            ..stored
        },
    ] {
        assert!(!workspace_counters_agree(changed, value), "{changed:?}");
    }

    for stored_status in STATUSES {
        for status in STATUSES {
            for (ready_at, resolved_commit) in [
                (None, None),
                (None, Some("commit")),
                (Some("ready"), None),
                (Some("ready"), Some("commit")),
            ] {
                for authority in [false, true] {
                    let save = WorkspaceSave {
                        expected: 4,
                        stored_revision: 4,
                        revision: 5,
                        execution_kept: true,
                        stored_status,
                        status,
                        stored_owner: "owner",
                        owner: "owner",
                        stored_sandbox: "sandbox",
                        sandbox: "sandbox",
                        ready_at,
                        resolved_commit,
                        authority,
                    };
                    let ready = status == WorkspaceStatus::Ready;
                    let plain = if authority {
                        SaveRoute::Publish
                    } else {
                        SaveRoute::Replace
                    };
                    let expected = if !ready || stored_status == WorkspaceStatus::Ready {
                        plain
                    } else {
                        match (ready_at, resolved_commit) {
                            (Some(event_at), Some(resolved_commit)) => SaveRoute::AppendReady {
                                event_at,
                                resolved_commit,
                            },
                            (Some(_), None) => SaveRoute::CommitMissing,
                            (None, _) => SaveRoute::ReadyTimeMissing,
                        }
                    };
                    assert_eq!(save_route(save), expected, "{save:?}");
                    for moved in [
                        WorkspaceSave {
                            owner: "other",
                            ..save
                        },
                        WorkspaceSave {
                            sandbox: "other",
                            ..save
                        },
                    ] {
                        assert_eq!(
                            save_route(moved),
                            if ready { SaveRoute::Conflict } else { plain }
                        );
                    }
                    for stale in [
                        WorkspaceSave {
                            stored_revision: 5,
                            ..save
                        },
                        WorkspaceSave {
                            revision: 4,
                            ..save
                        },
                        WorkspaceSave {
                            revision: 6,
                            ..save
                        },
                        WorkspaceSave {
                            execution_kept: false,
                            ..save
                        },
                        WorkspaceSave {
                            expected: u64::MAX,
                            stored_revision: u64::MAX,
                            revision: 0,
                            ..save
                        },
                    ] {
                        assert_eq!(save_route(stale), SaveRoute::Conflict, "{stale:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_workspace_row_with_one_changed_column_is_refused() {
    use cma_core_store::workspaces::{read_list_workspace, read_workspace, workspace_document};
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::sandbox::{TypedFailure, Workspace, WorkspaceOrigin};
    use mongodb::bson::{doc, Bson, Document};

    let refused = |row: &Document| {
        assert!(
            matches!(
                read_workspace(row),
                Err(SandboxStoreError::Corrupt(reason)) if reason == "workspace query fields disagree with its aggregate"
            ),
            "{row:?}"
        );
        assert!(read_list_workspace(&mut row.clone()).is_err());
    };
    let origins = [
        (
            WorkspaceOrigin::Manual,
            doc! { "origin_type": "manual", "origin_index": Bson::Null, "origin_launch_id": Bson::Null, "origin_operation_id": Bson::Null },
        ),
        (
            WorkspaceOrigin::SandboxProfile { index: 7 },
            doc! { "origin_type": "sandbox_profile", "origin_index": 7_i64, "origin_launch_id": Bson::Null, "origin_operation_id": Bson::Null },
        ),
        (
            WorkspaceOrigin::Trigger {
                launch_id: "launch".into(),
            },
            doc! { "origin_type": "trigger", "origin_index": Bson::Null, "origin_launch_id": "launch", "origin_operation_id": Bson::Null },
        ),
        (
            WorkspaceOrigin::Lifecycle {
                operation_id: "operation".into(),
            },
            doc! { "origin_type": "lifecycle", "origin_index": Bson::Null, "origin_launch_id": Bson::Null, "origin_operation_id": "operation" },
        ),
    ];
    for status in STATUSES {
        for (origin, columns) in &origins {
            let mut workspace = sample(status);
            workspace.origin = origin.clone();
            let row = workspace_document(&workspace).unwrap();
            for (column, value) in columns {
                assert_eq!(row.get(column), Some(value));
            }
            assert_eq!(read_workspace(&row).unwrap(), workspace);
            assert_eq!(read_list_workspace(&mut row.clone()).unwrap(), workspace);

            for column in row.keys() {
                if column == "record" || column == "document_schema_version" {
                    continue;
                }
                let mut missing = row.clone();
                missing.remove(column);
                let older = column == "shard_id"
                    || (column == "origin_operation_id"
                        && columns.get(column) == Some(&Bson::Null));
                if older {
                    assert_eq!(read_workspace(&missing).unwrap(), workspace);
                } else {
                    refused(&missing);
                }
                for foreign in [
                    Bson::String("foreign".into()),
                    Bson::Int32(9_999),
                    Bson::Double(3.0),
                ] {
                    let mut changed = row.clone();
                    changed.insert(column, foreign);
                    refused(&changed);
                }
            }
            // Only the shard has two integer widths.
            let mut wide = row.clone();
            wide.insert("shard_id", i64::from(row.get_i32("shard_id").unwrap()));
            assert_eq!(read_workspace(&wide).unwrap(), workspace);
            for column in ["revision", "next_worktree_number", "origin_index"] {
                if let Some(Bson::Int64(number)) = row.get(column) {
                    let mut narrow = row.clone();
                    narrow.insert(column, i32::try_from(*number).unwrap());
                    refused(&narrow);
                }
            }
        }
    }

    let mut discarded = sample(WorkspaceStatus::Failed);
    for (class, release) in [
        ("prepare_failed", Bson::Null),
        (
            Workspace::INITIALIZATION_DISCARDED_CLASS,
            Bson::String("2026-09-05T00:01:00Z".into()),
        ),
    ] {
        discarded.failed = Some(TypedFailure {
            class: class.into(),
            detail: "detail".into(),
        });
        assert_eq!(
            workspace_document(&discarded).unwrap().get("removed_at"),
            Some(&release)
        );
    }
}

#[test]
fn a_workspace_save_selects_its_write_from_the_stored_workspace() {
    use cma_core_store::workspaces::{
        new_workspace_document, select_workspace_write, WorkspaceWrite,
    };
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::sandbox::ProvisioningExecution;

    let mut first = sample(WorkspaceStatus::Preparing);
    assert!(matches!(
        new_workspace_document(&first),
        Err(SandboxStoreError::Conflict)
    ));
    first.revision = 1;
    assert_eq!(
        new_workspace_document(&first).unwrap().get("revision"),
        Some(&mongodb::bson::Bson::Int64(1))
    );

    let stored = sample(WorkspaceStatus::Preparing);
    let mut ready = sample(WorkspaceStatus::Ready);
    ready.revision = 5;
    let select =
        |stored: &layer2_core::sandbox::Workspace,
         next: &layer2_core::sandbox::Workspace,
         authority| { select_workspace_write(4, stored.clone(), next, authority) };
    assert!(matches!(
        select(&stored, &ready, false),
        Err(SandboxStoreError::InvalidTransaction(
            "ready workspace timestamp missing"
        ))
    ));
    ready.ready_at = Some("2026-09-05T00:02:00Z".into());
    assert!(matches!(
        select(&stored, &ready, false),
        Err(SandboxStoreError::InvalidTransaction(
            "ready workspace commit missing"
        ))
    ));
    ready.resolved_commit = Some("c".repeat(40));
    for authority in [false, true] {
        assert!(matches!(
            select(&stored, &ready, authority),
            Ok(WorkspaceWrite::AppendReady { event_at, resolved_commit })
                if event_at == "2026-09-05T00:02:00Z" && resolved_commit == "c".repeat(40)
        ));
    }

    let mut pinned = stored.clone();
    pinned.revision = 5;
    pinned.work.execution = Some(ProvisioningExecution::default());
    assert!(matches!(
        select(&stored, &pinned, false),
        Ok(WorkspaceWrite::Replace)
    ));
    assert!(matches!(
        select(&stored, &pinned, true),
        Ok(WorkspaceWrite::Publish(current)) if *current == stored
    ));
    let mut changed = pinned.clone();
    changed.revision = 6;
    changed.work.execution = None;
    assert!(matches!(
        select_workspace_write(5, pinned, &changed, false),
        Err(SandboxStoreError::Conflict)
    ));
}

fn sample(status: WorkspaceStatus) -> layer2_core::sandbox::Workspace {
    use layer2_core::profiles::{
        WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
    };
    use layer2_core::sandbox::{Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceWorkState};
    use layer2_core::{SandboxId, SubjectId, WorkspaceId, WorkspaceProfileId};
    Workspace {
        id: WorkspaceId("wks_row".into()),
        sandbox_id: SandboxId("sbx_row".into()),
        owner: SubjectId("owner".into()),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_row".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status,
        work: WorkspaceWorkState::new("2026-09-05T00:01:00Z".into()),
        next_worktree_number: 3,
        created_at: "2026-09-05T00:00:00Z".into(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 4,
    }
}

#[test]
fn a_scoped_claim_keeps_its_exact_document() {
    use cma_core_store::{work_claim_authority::eligible, workspaces::scoped_claim_filter};
    use cma_sandbox_domain::placement::{ScopedCandidate, WorkScope};
    use mongodb::bson::{doc, serialize_to_bson, Bson};

    let workspace = sample(WorkspaceStatus::Preparing);
    let work = serialize_to_bson(&workspace.work).unwrap();
    let candidate = ScopedCandidate {
        sandbox_id: workspace.sandbox_id.clone(),
        id: workspace,
        shard_id: 7,
        placement_revision: 3,
    };
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[6, 7],
        placement_revision: 3,
    };
    let until = "2026-09-05T00:02:00Z";
    let filter = scoped_claim_filter(&scope, &candidate, until).unwrap();
    let parts = filter.get_array("$and").unwrap();
    assert_eq!(parts.len(), 2);
    let mut row = parts[0].as_document().unwrap().clone();
    // The accepted versions belong to the envelope.
    assert!(row.contains_key("document_schema_version"));
    row.insert("document_schema_version", "accepted");
    assert_eq!(
        row,
        doc! {
            "_id": "wks_row",
            "document_schema_version": "accepted",
            "shard_id": {"$eq": 7_i32, "$in": [6_i32, 7_i32]},
            "sandbox_id": "sbx_row",
            "owner": "owner",
            "revision": 4_i64,
            "status": "preparing",
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "$expr": {"$and": [
                {"$eq": ["$shard_id", 7_i32]},
                {"$eq": ["$sandbox_id", {"$literal": "sbx_row"}]},
                {"$eq": ["$record.sandbox_id", {"$literal": "sbx_row"}]},
                {"$eq": ["$record.owner", {"$literal": "owner"}]},
                {"$eq": ["$record.revision", 4_i64]},
                {"$eq": ["$record.work", {"$literal": work}]},
            ]},
        }
    );
    assert_eq!(parts[1], Bson::Document(eligible(until).unwrap()));
}
