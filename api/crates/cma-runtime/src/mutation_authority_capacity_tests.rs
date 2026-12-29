use super::*;
use cma_runtime_wire::workspace::{WorktreeRef, WorktreeRequest};

fn config(name: &str) -> RuntimeConfig {
    let config = RuntimeConfig::for_test(std::env::temp_dir().join(format!(
        "cma-authority-capacity-{}-{name}",
        std::process::id()
    )));
    let _ = std::fs::remove_dir_all(&config.state_root);
    config
}

fn add() -> Operation {
    Operation::add_worktree(&WorktreeRequest::new(
        "worktree:project:agent:add:v1",
        "project",
        "agent",
        "a".repeat(40),
    ))
}

fn remove() -> Operation {
    Operation::remove_worktree(&WorktreeRef::new(
        "worktree:project:agent:remove:v1",
        "project",
        "agent",
    ))
}

fn seed(config: &RuntimeConfig, fence: u64, operation: &Operation) -> std::path::PathBuf {
    let record = Record::new(config, fence, operation);
    let path = io::record_path(
        &crate::mutation_scope::root(config, &operation.subject),
        &record,
    );
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    path
}

#[test]
fn thousands_of_fresh_fences_retain_only_max_present_and_first_max_absent() {
    let config = config("fresh-fences");
    for fence in 1..=4097 {
        admit(&config, fence, &add()).unwrap();
    }
    assert_eq!(records(&config).unwrap().len(), 1);
    assert_eq!(recovery_fence(&config, &add()).unwrap(), Some(4097));
    assert_eq!(
        admit(&config, 4096, &add()).unwrap_err().code,
        "mutation_authority_stale"
    );
    for fence in 4097..=4100 {
        admit(&config, fence, &remove()).unwrap();
    }
    let records = records(&config).unwrap();
    assert_eq!(records.len(), 3);
    assert!(records
        .iter()
        .any(|row| row.disposition == Disposition::Absent && row.authority_fence == 4097));
    assert!(records
        .iter()
        .any(|row| row.disposition == Disposition::Absent && row.authority_fence == 4100));
    assert_eq!(
        admit(&config, 4101, &add()).unwrap_err().code,
        "mutation_authority_retired"
    );
    std::fs::remove_dir_all(&config.state_root).unwrap();
}

#[test]
fn authority_at_4096_is_held_without_rewrite_but_safe_history_can_fold() {
    for count in [4095, 4096] {
        let config = config(&format!("bound-{count}"));
        for fence in 1..=count {
            seed(&config, fence, &add());
        }
        let result = admit(&config, count + 1, &add());
        if count == 4096 {
            let error = result.unwrap_err();
            assert_eq!(error.code, "mutation_journal_legacy_limit");
            assert!(!error.retryable);
            assert_eq!(records(&config).unwrap().len(), 4096);
            assert_eq!(recovery_fence(&config, &add()).unwrap(), Some(4096));
        } else {
            result.unwrap();
            assert_eq!(records(&config).unwrap().len(), 1);
            assert_eq!(recovery_fence(&config, &add()).unwrap(), Some(4096));
        }
        std::fs::remove_dir_all(&config.state_root).unwrap();
    }
}

#[test]
fn crash_after_publish_before_any_or_some_deletes_keeps_newest_authority() {
    for remaining in [vec![1, 2, 3], vec![2, 3], vec![3]] {
        let config = config(&format!("crash-{}", remaining.len()));
        for fence in remaining {
            seed(&config, fence, &add());
        }
        // Model a durable publish followed by zero/some/all predecessor deletes.
        assert_eq!(recovery_fence(&config, &add()).unwrap(), Some(3));
        assert_eq!(
            admit(&config, 2, &remove()).unwrap_err().code,
            "mutation_authority_stale"
        );
        admit(&config, 3, &add()).unwrap();
        assert_eq!(records(&config).unwrap().len(), 1);
        admit(&config, 3, &remove()).unwrap();
        for fence in [4, 5] {
            seed(&config, fence, &remove());
        }
        admit(&config, 5, &remove()).unwrap();
        let rows = records(&config).unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows
            .iter()
            .any(|row| row.disposition == Disposition::Absent && row.authority_fence == 3));
        assert_eq!(
            admit(&config, 6, &add()).unwrap_err().code,
            "mutation_authority_retired"
        );
        std::fs::remove_dir_all(&config.state_root).unwrap();
    }
}

#[test]
fn hidden_identity_conflict_and_illegal_recreation_hold_before_pruning() {
    for recreate in [false, true] {
        let config = config(&format!("invalid-{recreate}"));
        seed(&config, 1, &add());
        if recreate {
            seed(&config, 2, &remove());
            seed(&config, 3, &add());
        } else {
            let mut changed = add();
            let Subject::AddWorktree { base, .. } = &mut changed.subject else {
                panic!()
            };
            *base = "b".repeat(40);
            changed = Operation::add_worktree(&WorktreeRequest::new(
                &changed.operation_id,
                "project",
                "agent",
                "b".repeat(40),
            ));
            seed(&config, 2, &changed);
            seed(&config, 3, &add());
        }
        assert_eq!(
            admit(&config, 4, &remove()).unwrap_err().code,
            "mutation_authority_corrupt"
        );
        assert_eq!(
            std::fs::read_dir(config.state_root.join("mutation-authority"))
                .unwrap()
                .count(),
            3
        );
        std::fs::remove_dir_all(&config.state_root).unwrap();
    }
}

#[test]
fn first_partial_pair_admission_keeps_its_journal_and_cleanup_reservations() {
    let config = config("partial-pair");
    seed(&config, 7, &add()); // interrupted pair before its second authority write
    let rows = records(&config).unwrap();
    let occupancy = crate::mutation_capacity::occupancy(&[], &rows, &[]).unwrap();
    assert_eq!(occupancy.missing_receipts, 1);
    assert_eq!(occupancy.cleanup_receipts, 1);
    assert_eq!(occupancy.reserved_authority_records, 3);
    admit(&config, 8, &add()).unwrap();
    assert_eq!(records(&config).unwrap().len(), 1);
    std::fs::remove_dir_all(&config.state_root).unwrap();
}

#[test]
fn failure_to_sync_a_survivor_never_deletes_a_predecessor() {
    let config = config("sync-failure");
    let predecessor = seed(&config, 1, &add());
    let survivor = seed(&config, 2, &add());
    let snapshot = files(&config).unwrap();
    // Force the retained-file sync to fail after validation, before deletion.
    std::fs::remove_file(&survivor).unwrap();
    let error = fold::prune(snapshot).err().unwrap();
    assert_eq!(error.code, "mutation_authority_unavailable");
    assert!(predecessor.exists());
    std::fs::remove_dir_all(&config.state_root).unwrap();
}

#[path = "mutation_authority_durability_tests.rs"]
mod durability_tests;

#[test]
fn recovery_holds_over_limit_authority_without_rewriting_the_source() {
    let config = config("recovery-over-limit");
    for fence in 1..=MAX_AUTHORITY_RECORDS as u64 {
        seed(&config, fence, &add());
    }
    let path = seed(&config, MAX_AUTHORITY_RECORDS as u64 + 1, &add());
    let original = std::fs::read(&path).unwrap();
    assert_eq!(
        admit(&config, u64::MAX, &add()).unwrap_err().code,
        "mutation_journal_legacy_limit"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        MAX_AUTHORITY_RECORDS + 1
    );
    std::fs::remove_dir_all(config.state_root).unwrap();
}

#[test]
fn recovery_folds_authority_without_losing_unsigned_fences_or_first_absent() {
    let config = config("recovery-fold");
    let historical_max = MAX_AUTHORITY_RECORDS as u64 - 1;
    for fence in 1..=historical_max {
        seed(&config, fence, &add());
    }
    assert_eq!(
        recovery_fence(&config, &add()).unwrap(),
        Some(historical_max)
    );
    admit(&config, u64::MAX - 1, &add()).unwrap();
    assert_eq!(records(&config).unwrap().len(), 1);
    admit(&config, u64::MAX - 1, &remove()).unwrap();
    admit(&config, u64::MAX, &remove()).unwrap();
    let rows = records(&config).unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows
        .iter()
        .any(|r| r.disposition == Disposition::Absent && r.authority_fence == u64::MAX - 1));
    assert_eq!(
        admit(&config, u64::MAX - 1, &remove()).unwrap_err().code,
        "mutation_authority_stale"
    );
    assert_eq!(
        admit(&config, u64::MAX, &add()).unwrap_err().code,
        "mutation_authority_retired"
    );
    // Original-format readers still understand the durable compacted fences.
    assert_eq!(
        crate::mutation_authority_v1::recovery_fence(&config, &remove()).unwrap(),
        Some(u64::MAX)
    );
    std::fs::remove_dir_all(config.state_root).unwrap();
}

#[test]
fn recovery_rejects_invalid_inventory_before_publishing_authority() {
    let config = config("recovery-temporary");
    let path = seed(&config, 1, &add());
    let original = std::fs::read(&path).unwrap();
    let temporary = config
        .state_root
        .join("mutation-authority/.authority-crash.tmp");
    std::fs::create_dir_all(config.state_root.join("runtime-mutations")).unwrap();
    let journal = config
        .state_root
        .join("runtime-mutations/.mutation-journal-partial.tmp");
    std::fs::write(&journal, b"{").unwrap();
    assert_eq!(
        admit(&config, 2, &add()).unwrap_err().code,
        "mutation_journal_corrupt"
    );
    assert_eq!(std::fs::read(&journal).unwrap(), b"{");
    assert_eq!(std::fs::read(path).unwrap(), original);
    assert_eq!(recovery_fence(&config, &add()).unwrap(), Some(1));
    std::fs::remove_file(journal).unwrap();
    std::fs::write(&temporary, b"{").unwrap();
    admit(&config, 2, &add()).unwrap();
    assert!(!temporary.exists());
    assert_eq!(recovery_fence(&config, &add()).unwrap(), Some(2));
    std::fs::remove_dir_all(config.state_root).unwrap();
}

#[test]
fn recovery_prune_failure_keeps_maximum_and_blocks_new_fence_until_sync() {
    let config = config("recovery-fold-crash");
    let historical_max = MAX_AUTHORITY_RECORDS as u64 - 1;
    for fence in 1..=historical_max {
        seed(&config, fence, &add());
    }
    let next = Record::new(&config, u64::MAX, &add()).inventory_name(&config);
    {
        let _fault = fold::fault::arm(
            Some((config.state_root.join("mutation-authority"), 1)),
            next.clone(),
        );
        assert_eq!(
            admit(&config, u64::MAX, &add()).unwrap_err().code,
            "mutation_authority_unavailable"
        );
        assert!(!next.exists());
        assert_eq!(
            recovery_fence(&config, &add()).unwrap(),
            Some(historical_max)
        );
    }
    admit(&config, u64::MAX, &add()).unwrap();
    assert_eq!(recovery_fence(&config, &add()).unwrap(), Some(u64::MAX));
    assert_eq!(records(&config).unwrap().len(), 1);
    std::fs::remove_dir_all(config.state_root).unwrap();
}

#[test]
fn recovery_hidden_identity_conflict_is_not_folded_away() {
    let config = config("recovery-fold-conflict");
    let original = add();
    let changed = Operation::add_worktree(&WorktreeRequest::new(
        "worktree:project:agent:add:v1",
        "project",
        "agent",
        "b".repeat(40),
    ));
    for fence in 1..=MAX_AUTHORITY_RECORDS as u64 {
        let operation = if fence == 100 { &changed } else { &original };
        seed(&config, fence, operation);
    }
    assert_eq!(
        admit(&config, u64::MAX, &remove()).unwrap_err().code,
        "mutation_authority_corrupt"
    );
    assert_eq!(
        std::fs::read_dir(config.state_root.join("mutation-authority"))
            .unwrap()
            .count(),
        MAX_AUTHORITY_RECORDS
    );
    std::fs::remove_dir_all(config.state_root).unwrap();
}
