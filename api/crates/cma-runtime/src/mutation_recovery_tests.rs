//! Preserve historical journal evidence across contract-4 startup.
use super::*;
use crate::supervisor::Supervisor;
use crate::writer_fence::SupervisorBoundary;

#[tokio::test]
async fn over_limit_history_remains_held_and_preserves_terminal_bytes_across_startup() {
    let config = config("recovery-startup");
    fill(&config, MAX_JOURNAL_ENTRIES + 1);
    let path = io::journal_path(&config.state_root, &remove(0).operation_id);
    let original = std::fs::read(&path).unwrap();
    for _ in 0..2 {
        let _supervisor = Supervisor::start(config.clone(), SupervisorBoundary::default())
            .await
            .unwrap();
        held(started(&config).unwrap_err());
        held(authority::admit(&config, u64::MAX, &remove(0)).unwrap_err());
        held(authority::admit(&config, 1, &add(5000)).unwrap_err());
        held(authority::admit(&config, 1, &remove(5000)).unwrap_err());
        assert_eq!(
            authority::recovery_fence(&config, &remove(0)).unwrap(),
            None
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            MAX_JOURNAL_ENTRIES + 1
        );
    }
    cleanup(&config);
}

fn seed_authority(config: &RuntimeConfig, fence: u64, operation: &Operation) {
    let row = authority::Record::new(config, fence, operation);
    let path = row.inventory_name(config);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_vec(&row).unwrap()).unwrap();
}

#[tokio::test]
async fn startup_preserves_started_home_cleanup_and_superseded_create_for_import() {
    let config = config("recovery-pending");
    let create = Operation {
        operation_id: "agent:old-home:home:create:v1".into(),
        request_sha256: "a".repeat(64),
        payload_sha256: "b".repeat(64),
        subject: Subject::CreateAgentHome {
            agent_id: "old-home".into(),
        },
    };
    let remove =
        Operation::remove_agent_home(&cma_runtime_wire::agent::AgentHomeRemoveRequest::new(
            "agent:old-home:home:remove:v1",
            cma_runtime_wire::agent::AgentSlot::new("old-home"),
        ));
    let create_path = write_record(&config, &record(&config, &create));
    let remove_path = write_record(&config, &record(&config, &remove));
    let create_bytes = std::fs::read(&create_path).unwrap();
    let remove_bytes = std::fs::read(&remove_path).unwrap();
    seed_authority(&config, 1, &create);
    seed_authority(&config, 2, &remove);
    let supervisor = Supervisor::start(config.clone(), SupervisorBoundary::default())
        .await
        .unwrap();
    assert!(!config.agent_home("old-home").exists());
    assert_eq!(std::fs::read(create_path).unwrap(), create_bytes);
    assert_eq!(std::fs::read(remove_path).unwrap(), remove_bytes);
    assert_eq!(authority::recovery_fence(&config, &create).unwrap(), None);
    assert_eq!(
        authority::recovery_fence(&config, &remove).unwrap(),
        Some(2)
    );
    assert_eq!(
        authority::admit(&config, u64::MAX, &create)
            .unwrap_err()
            .code,
        "mutation_authority_retired"
    );
    drop(supervisor);
    cleanup(&config);
}

#[test]
fn recovery_preserves_failed_unknown_and_mismatched_replays_while_allowing_reserved_cleanup() {
    let config = config("recovery-terminal");
    for (index, status) in [(5000, Status::Failed), (5001, Status::Indeterminate)] {
        let operation = add(index);
        let mut row = record(&config, &operation);
        row.status = status;
        row.failure = Some(stored_failure(&RuntimeError::rejected(
            if status == Status::Failed {
                "test_failed"
            } else {
                "runtime_mutation_outcome_unknown"
            },
            "original durable failure",
        )));
        let path = write_record(&config, &row);
        let bytes = std::fs::read(&path).unwrap();
        for fence in [1, 2, u64::MAX] {
            authority::admit(&config, fence, &operation).unwrap();
        }
        let replay = begin::<serde_json::Value>(&config, &operation).unwrap();
        match replay {
            Begin::Failed(error) if status == Status::Failed => {
                assert_eq!(error.detail, "original durable failure")
            }
            Begin::Indeterminate(error) if status == Status::Indeterminate => {
                assert_eq!(error.detail, "original durable failure")
            }
            other => panic!("changed terminal result: {other:?}"),
        }
        let changed = Operation::add_worktree(&WorktreeRequest::new(
            &operation.operation_id,
            "project",
            format!("a-{index}"),
            "b".repeat(40),
        ));
        assert_eq!(
            begin::<serde_json::Value>(&config, &changed)
                .unwrap_err()
                .code,
            "runtime_mutation_replay_mismatch"
        );
        authority::admit(&config, u64::MAX, &remove(index)).unwrap();
        let Begin::New(ticket) = begin::<WorktreeRemoveReceipt>(&config, &remove(index)).unwrap()
        else {
            panic!()
        };
        ticket
            .complete(&terminal(&config, &remove(index)).receipt.unwrap())
            .unwrap();
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        assert_eq!(
            authority::admit(&config, u64::MAX, &operation)
                .unwrap_err()
                .code,
            "mutation_authority_retired"
        );
    }
    cleanup(&config);
}

#[test]
fn recovery_validates_all_replacements_before_applying_and_recovers_an_interrupted_commit() {
    let config = config("recovery-replacement");
    let operation = remove(5000);
    let path = write_record(&config, &record(&config, &operation));
    let temporary = path.with_file_name(".mutation-journal-terminal.tmp");
    let partial = path.with_file_name(".mutation-journal-partial.tmp");
    let terminal_bytes = encode_record(&terminal(&config, &operation)).unwrap();
    std::fs::write(&temporary, &terminal_bytes).unwrap();
    std::fs::write(&partial, b"{").unwrap();
    let before = std::fs::read(&path).unwrap();
    assert_eq!(
        started(&config).unwrap_err().code,
        "mutation_journal_corrupt"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(temporary.exists() && partial.exists());
    std::fs::remove_file(partial).unwrap(); // fixture restores the modeled interrupted commit
    assert!(started(&config).unwrap().is_empty());
    assert!(!temporary.exists());
    assert!(started(&config).unwrap().is_empty());
    assert_eq!(std::fs::read(path).unwrap(), terminal_bytes);
    cleanup(&config);
}

#[test]
fn recovery_reserves_a_terminal_slot_and_limits_physical_entries() {
    let config = config("recovery-hard-bound");
    fill(&config, MAX_JOURNAL_ENTRIES - 1);
    assert!(started(&config).unwrap().is_empty());
    write_record(&config, &terminal(&config, &remove(9000)));
    held(started(&config).unwrap_err());
    write_record(&config, &terminal(&config, &remove(9001)));
    held(inventory(&config).unwrap_err());
    cleanup(&config);
}

#[test]
fn recovery_keeps_retained_home_and_active_generation_scopes_separate() {
    let mut config = config("recovery-generation");
    config.home_identity = Some("a".repeat(43));
    std::fs::create_dir_all(&config.home).unwrap();
    crate::persistent_home::initialize(&config).unwrap();
    fill(&config, MAX_JOURNAL_ENTRIES - 2);
    let close = Operation::close_agent(&cma_runtime_wire::agent::AgentCloseRequest::new(
        "agent:process:close:v1",
        cma_runtime_wire::agent::AgentSlot::new("process"),
    ));
    let path = write_record(&config, &record(&config, &close));
    seed_authority(&config, u64::MAX, &close);
    assert_eq!(started(&config).unwrap().len(), 1);
    config.generation = 2;
    crate::persistent_home::initialize(&config).unwrap();
    assert!(started(&config).unwrap().is_empty());
    assert!(path.exists());
    assert_eq!(inventory(&config).unwrap().len(), MAX_JOURNAL_ENTRIES - 2);
    assert_eq!(authority::recovery_fence(&config, &close).unwrap(), None);
    let foreign = RuntimeConfig {
        sandbox_id: "foreign".into(),
        ..config.clone()
    };
    assert!(started(&foreign).is_err());
    cleanup(&config);
}

#[test]
fn recovery_scan_bounds_each_record_without_dropping_any_receipt() {
    let config = config("recovery-byte-bound");
    let row = terminal(&config, &remove(0));
    let path = write_record(&config, &row);
    let mut bytes = encode_record(&row).unwrap();
    bytes.resize(MAX_JOURNAL_BYTES as usize, b' ');
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(inventory(&config).unwrap(), vec![remove(0)]);
    let oversized_row = terminal(&config, &remove(1));
    let oversized = write_record(&config, &oversized_row);
    let mut oversized_bytes = encode_record(&oversized_row).unwrap();
    oversized_bytes.resize(MAX_JOURNAL_BYTES as usize + 1, b' ');
    std::fs::write(&oversized, &oversized_bytes).unwrap();
    assert_eq!(
        inventory(&config).unwrap_err().code,
        "mutation_journal_corrupt"
    );
    assert_eq!(std::fs::read(oversized).unwrap(), oversized_bytes);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    cleanup(&config);
}
