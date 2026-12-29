use cma_runtime_wire::workspace::{
    WorkspaceReceipt, WorkspaceRemoveReceipt, WorkspaceRemoveRequest, WorkspaceRequest,
    WorkspaceSource,
};

use super::*;
use crate::config::RuntimeConfig;

fn config(name: &str) -> RuntimeConfig {
    let home = std::env::temp_dir().join(format!(
        "cma-workspace-journal-{}-{name}",
        std::process::id()
    ));
    let config = RuntimeConfig::for_test(home);
    let _ = std::fs::remove_dir_all(&config.home);
    let _ = std::fs::remove_dir_all(&config.state_root);
    std::fs::create_dir_all(&config.home).unwrap();
    config
}

fn request() -> WorkspaceRequest {
    WorkspaceRequest::new(
        "workspace:wks_journal:prepare:v1",
        "wks_journal",
        "project",
        WorkspaceSource::Init,
    )
}

fn begin_prepare(
    config: &RuntimeConfig,
    request: &WorkspaceRequest,
) -> Result<Begin<WorkspaceReceipt>> {
    begin(
        &config.state_root,
        &config.home,
        config.allow_local_git,
        &config.sandbox_id,
        &request.workspace_id,
        "prepare",
        &request.operation_id,
        &request.request_sha256,
        request,
    )
}

fn begin_ticket(config: &RuntimeConfig, request: &WorkspaceRequest) -> Ticket {
    match begin_prepare(config, request).unwrap() {
        Begin::New(ticket) => ticket,
        _ => panic!("new operation did not create a journal ticket"),
    }
}

fn receipt(config: &RuntimeConfig, request: &WorkspaceRequest) -> WorkspaceReceipt {
    WorkspaceReceipt {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        workspace_id: request.workspace_id.clone(),
        name: request.name.clone(),
        path: config
            .home
            .join(&request.name)
            .to_string_lossy()
            .into_owned(),
        resolved_commit: "0".repeat(40),
        source_commit: None,
    }
}

fn scan(config: &RuntimeConfig) -> Result<Vec<Pending>> {
    started(
        &config.state_root,
        &config.sandbox_id,
        &config.home,
        config.allow_local_git,
    )
}

fn cleanup(config: &RuntimeConfig) {
    let _ = std::fs::remove_dir_all(&config.home);
    let _ = std::fs::remove_dir_all(&config.state_root);
}

#[test]
fn every_durable_removal_state_blocks_new_and_recovering_preparations() {
    for status in [
        Status::Started,
        Status::Completed,
        Status::Failed,
        Status::Indeterminate,
    ] {
        let config = config(&format!("remove-barrier-{status:?}"));
        let prepare = request();
        let prepare_ticket = begin_ticket(&config, &prepare);
        let prepare_path = prepare_ticket.path.clone();
        let Begin::Started(replayed) = begin_prepare(&config, &prepare).unwrap() else {
            panic!("existing preparation did not replay its started ticket");
        };
        assert_eq!(replayed.record, prepare_ticket.record);
        let remove = WorkspaceRemoveRequest::new(
            "workspace:wks_journal:remove:v1",
            "wks_journal",
            "project",
        );
        let Begin::New(ticket) = begin::<WorkspaceRemoveReceipt, _>(
            &config.state_root,
            &config.home,
            config.allow_local_git,
            &config.sandbox_id,
            &remove.workspace_id,
            "remove",
            &remove.operation_id,
            &remove.request_sha256,
            &remove,
        )
        .unwrap() else {
            panic!("expected a new removal intent")
        };
        match status {
            Status::Started => (),
            Status::Completed => ticket
                .complete(&WorkspaceRemoveReceipt {
                    operation_id: remove.operation_id,
                    request_sha256: remove.request_sha256,
                    workspace_id: remove.workspace_id,
                })
                .unwrap(),
            Status::Failed => ticket
                .fail(&RuntimeError::rejected(
                    "workspace_invalid",
                    "cannot inspect existing directory",
                ))
                .unwrap(),
            Status::Indeterminate => {
                ticket
                    .indeterminate("removal outcome needs recovery")
                    .unwrap();
            }
        }

        let pending = scan(&config).unwrap();
        assert!(pending.iter().all(|entry| entry.kind == "remove"));
        assert_eq!(pending.len(), usize::from(status == Status::Started));
        let stored = io::read_record(&prepare_path).unwrap().unwrap();
        assert_eq!(stored.status, Status::Failed);
        assert_eq!(stored.failure.unwrap().code, "workspace_removed");
        let blocked = begin_prepare(&config, &prepare);
        assert!(
            matches!(blocked, Err(error) if error.code == "workspace_removed" && !error.retryable)
        );
        let successor = WorkspaceRequest::new(
            "workspace:wks_next:prepare:v1",
            "wks_next",
            "project",
            WorkspaceSource::Init,
        );
        let _ = begin_ticket(&config, &successor);
        cleanup(&config);
    }
}

#[test]
fn journal_scan_rejects_a_valid_record_under_a_renamed_or_duplicate_filename() {
    let config = config("renamed");
    let request = request();
    let ticket = begin_ticket(&config, &request);
    let renamed = ticket
        .path
        .with_file_name(format!("{}.json", "f".repeat(64)));
    std::fs::rename(&ticket.path, &renamed).unwrap();

    let error = scan(&config).unwrap_err();
    assert_eq!(error.code, "workspace_journal_corrupt");
    assert!(error.detail.contains("not canonical"));
    cleanup(&config);
}

#[cfg(unix)]
#[test]
fn journal_scan_never_follows_a_canonical_entry_symlink() {
    let config = config("no-follow");
    let request = request();
    let ticket = begin_ticket(&config, &request);
    let outside = config.state_root.join("outside.json");
    std::fs::rename(&ticket.path, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &ticket.path).unwrap();

    let error = scan(&config).unwrap_err();
    assert!(matches!(
        error.code.as_str(),
        "workspace_journal_corrupt" | "workspace_journal_io_failed"
    ));
    cleanup(&config);
}

#[test]
fn durable_terminal_temp_is_promoted_after_a_crash_before_rename() {
    let config = config("temp-recovery");
    let request = request();
    let ticket = begin_ticket(&config, &request);
    let mut terminal = ticket.record.clone();
    terminal.status = Status::Completed;
    terminal.receipt = Some(serde_json::to_value(receipt(&config, &request)).unwrap());
    let temporary = ticket.path.with_file_name(".workspace-journal-crash.tmp");
    std::fs::write(&temporary, encode_record(&terminal).unwrap()).unwrap();

    assert!(scan(&config).unwrap().is_empty());
    assert!(!temporary.exists());
    let replay = begin::<WorkspaceReceipt, _>(
        &config.state_root,
        &config.home,
        config.allow_local_git,
        &config.sandbox_id,
        &request.workspace_id,
        "prepare",
        &request.operation_id,
        &request.request_sha256,
        &request,
    )
    .unwrap();
    assert!(matches!(replay, Begin::Completed(found) if found == receipt(&config, &request)));
    cleanup(&config);
}

#[test]
fn semantic_receipt_corruption_is_refused_before_replay() {
    let config = config("receipt-corrupt");
    let request = request();
    let ticket = begin_ticket(&config, &request);
    let mut wrong = receipt(&config, &request);
    wrong.path = config
        .home
        .join("another-workspace")
        .to_string_lossy()
        .into_owned();
    ticket.complete(&wrong).unwrap();

    let error = scan(&config).unwrap_err();
    assert_eq!(error.code, "workspace_journal_corrupt");
    assert!(error.detail.contains("request or receipt"));
    cleanup(&config);
}

#[test]
fn retryable_failure_cannot_be_frozen_as_a_terminal_record() {
    let config = config("retryable");
    let request = request();
    let ticket = begin_ticket(&config, &request);
    let error = ticket
        .fail(&RuntimeError::unavailable(
            "workspace_io_failed",
            "temporary filesystem failure",
        ))
        .unwrap_err();
    assert_eq!(error.code, "workspace_journal_corrupt");
    assert_eq!(scan(&config).unwrap().len(), 1);
    cleanup(&config);
}

#[test]
fn scan_stops_at_the_directory_entry_bound() {
    let config = config("entry-bound");
    let request = request();
    let ticket = begin_ticket(&config, &request);
    let bytes = std::fs::read(&ticket.path).unwrap();
    let directory = ticket.path.parent().unwrap();
    for index in 0..MAX_JOURNAL_ENTRIES {
        std::fs::write(
            directory.join(format!(".workspace-journal-{index}.tmp")),
            &bytes,
        )
        .unwrap();
    }
    let error = scan(&config).unwrap_err();
    assert_eq!(error.code, "workspace_journal_corrupt");
    assert!(error.detail.contains("too many entries"));
    cleanup(&config);
}

mod trash_tests {
    use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath, SweepCursor};
    use std::fs;
    use std::path::Path;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn trash_reclaims_verified_legacy_entries_and_current_artifacts_without_replay() {
        use crate::workspace_removal_paths::trash_destination;
        use serde_json::json;

        let fixture = crate::workspace_source::tests::RecoveryFixture::unstarted();
        let config = &fixture.config;
        let selection = crate::ledger_format::select(config).unwrap();
        crate::persistent_home::initialize(config).unwrap();
        let ledger = selection.open(config).await.unwrap().unwrap();
        let runtime = tokio::runtime::Handle::current();
        let legacy_authority = crate::workspace_journal::LegacyTrash {
            config: config.clone(),
            read_indexed: Some(Box::new(move |operation| {
                runtime.block_on(ledger.trash_receipt_evidence(operation.to_owned()))
            })),
        };
        let home = &config.home;
        let root = home.join(".trash");
        fs::create_dir_all(&root).unwrap();
        let database = config.state_root.join("mutation-ledger-v2/ledger.sqlite3");
        let db = rusqlite::Connection::open(&database).unwrap();
        let mut rank = 0;
        let mut record = |operation: &str, scope: serde_json::Value, action, state, outcome| {
            rank += 1;
            let scope = scope.to_string();
            db.execute(
                "INSERT OR IGNORE INTO mutation_scopes(scope,current_fence) VALUES (?,zeroblob(8))",
                [&scope],
            )
            .unwrap();
            db.execute(
                "INSERT INTO mutation_receipts
                    (scope,operation,action,origin,fingerprint,sandbox_barrier,workspace_barrier,generation,
                     admission_rank,descendants,state,terminal_rank,outcome)
                 VALUES (?,?,?,x'0000000000000001',?,0,0,zeroblob(8),?,0,?,?,?)",
                rusqlite::params![scope, operation, action, vec![0xaa_u8; 32], rank, state,
                    rank, serde_json::to_vec(&outcome).unwrap()],
            ).unwrap();
        };
        let workspace_scope = |id: &str| json!({"kind": "workspace", "workspace": id});
        let legacy = |source: &str, operation: &str, marker: Option<&str>| {
            let path = home.join(source);
            fs::create_dir_all(&path).unwrap();
            if let Some(id) = marker {
                fs::create_dir_all(path.join(".git/info")).unwrap();
                fs::write(path.join(".git/info/cma-workspace-id"), id).unwrap();
            }
            let identity = OwnedPath::capture(home, &path).unwrap().identity();
            let retired =
                trash_destination(&root, Path::new(source), identity, operation, None, false)
                    .unwrap();
            fs::rename(path, &retired).unwrap();
            (retired, identity)
        };
        let mut retained = Vec::new();
        for (index, observed, source) in [
            (0, Some("removed"), "old-workspace"),
            (1, Some("successor"), "old-workspace"),
            (2, Some("removed"), "wrong-source"),
            (3, None, "old-workspace"),
            (4, None, "old-workspace"),
        ] {
            let operation = format!("{:064x}", index + 1);
            let (path, _) = legacy(source, &operation, observed);
            if index == 4 {
                fs::write(path.join(".git"), "gitdir: lost").unwrap();
            }
            record(
                &operation,
                workspace_scope("removed"),
                "remove_workspace",
                2,
                json!({"kind": "completed", "receipt": {"rt_op_id": operation, "workspace_id": "removed"}}),
            );
            if index != 0 {
                retained.push(path);
            }
        }
        record(
            &"f".repeat(64),
            workspace_scope("removed"),
            "initialize_workspace",
            2,
            json!({"kind": "completed", "receipt": {"rt_op_id": "init", "setup_commands": [],
                "workspace": {"workspace_id": "removed", "name": "old-workspace",
                    "path": "old-workspace", "resolved_commit": "fixture"}}}),
        );
        for (lead, matching, recorded_source) in [
            ('d', true, None),
            ('c', false, None),
            ('b', true, Some("wrong-checkout")),
            ('a', true, Some("staged-workspace")),
        ] {
            let discard: String = std::iter::repeat_n(lead, 64).collect();
            let staged = format!(".cma/staging/{discard}/checkout/staged-workspace");
            let (retired, identity) = legacy(&staged, &discard, Some("discarded"));
            let fingerprint = if matching { "a" } else { "b" };
            let intent = json!({"rt_op_id": discard, "request_sha256": fingerprint.repeat(64)});
            if !matching || recorded_source == Some("wrong-checkout") {
                retained.push(retired);
            }
            let stage = home.join(".cma/staging").join(&discard);
            let mut discarded =
                json!({"intent": intent, "checkout": {"state": "Isolated", "identity": identity}});
            if let Some(name) = recorded_source {
                discarded["source_name"] = json!(name);
            }
            for (file, payload) in [
                ("intent.json", intent.clone()),
                ("discarded.json", discarded),
            ] {
                fs::write(stage.join(file), serde_json::to_vec(&payload).unwrap()).unwrap();
            }
            record(
                &discard,
                workspace_scope("discarded"),
                "initialize_workspace",
                3,
                json!({"kind": "failed", "code": "workspace_initialize_discarded", "detail": "fixture"}),
            );
        }
        let purge = "e".repeat(64);
        legacy(".cma/agents/slot/home", &purge, None);
        record(
            &purge,
            json!({"kind": "agent_slot", "workspace": "removed", "slot": "slot"}),
            "purge_agent_slot",
            2,
            json!({"kind": "completed", "receipt": {"rt_op_id": purge, "slot": "slot"}}),
        );
        drop(db);
        let original_database = database.with_extension("preserved");
        fs::rename(&database, &original_database).unwrap();
        fs::copy(&original_database, &database).unwrap();
        let replacement = rusqlite::Connection::open(&database).unwrap();
        let substitute = json!({"kind": "completed", "receipt": {"rt_op_id": "f".repeat(64),
            "setup_commands": [], "workspace": {"workspace_id": "removed", "name": "wrong-source",
                "path": "wrong-source", "resolved_commit": "fixture"}}});
        replacement
            .execute(
                "UPDATE mutation_receipts SET outcome=? WHERE operation=?",
                rusqlite::params![serde_json::to_vec(&substitute).unwrap(), "f".repeat(64)],
            )
            .unwrap();
        drop(replacement);
        assert_eq!(
            tokio::task::block_in_place(|| SweepCursor::default()
                .sweep_with_legacy(home, Some(&legacy_authority), 32)
                .unwrap()),
            0
        );
        fs::rename(original_database, &database).unwrap();
        for source in [
            ".cma/agents/slot/home",
            "workspace/.worktrees/tree",
            "workspace/.git/worktrees/registration",
        ] {
            let path = home.join(source);
            fs::create_dir_all(&path).unwrap();
            let owned = OwnedPath::capture(home, &path).unwrap();
            atomic_move_to_trash(home, &owned, "current-operation").unwrap();
        }
        retained.push(legacy("unproven", "unknown-operation", None).0);
        assert_eq!(
            tokio::task::block_in_place(|| SweepCursor::default()
                .sweep_with_legacy(home, Some(&legacy_authority), 32)
                .unwrap()),
            7
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), retained.len());
        assert!(retained.iter().all(|path| path.is_dir()));
    }
}
