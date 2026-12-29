use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;

fn config(name: &str) -> RuntimeConfig {
    let home = std::env::temp_dir().join(format!("cma-install-{}-{name}", std::process::id()));
    let config = RuntimeConfig::for_test(home);
    let _ = std::fs::remove_dir_all(&config.home);
    let _ = std::fs::remove_dir_all(&config.checkpoint_root);
    std::fs::create_dir_all(&config.home).unwrap();
    config
}

fn request(name: &str, command: &str) -> InstallIntent {
    InstallIntent::from_plan(
        format!("sandbox-install-v1:{name}"),
        CommandPlan {
            commands: vec![command.into()],
            timeout_seconds: 5,
            total_timeout_seconds: cma_runtime_wire::runtime::DEFAULT_TOTAL_TIMEOUT_SECONDS,
            output_limit_bytes: 32 * 1024,
        },
    )
}

fn cleanup(config: &RuntimeConfig) {
    std::fs::remove_dir_all(&config.home).unwrap();
    std::fs::remove_dir_all(&config.checkpoint_root).unwrap();
}

fn state_directory(config: &RuntimeConfig) -> PathBuf {
    config.checkpoint_root.join("runtime-state")
}

fn state_path(config: &RuntimeConfig) -> PathBuf {
    state_directory(config).join("install-v2.json")
}

#[tokio::test]
async fn completed_install_replays_after_recovery_without_rerunning() {
    let config = config("completed-replay");
    let operation = "a".repeat(64);
    let plan = CommandPlan {
        commands: vec!["printf 'ran\\n' >> runs".into()],
        timeout_seconds: 2,
        total_timeout_seconds: 3,
        output_limit_bytes: 1024,
    };
    let first = run_bootstrap(&config, &operation, plan.clone())
        .await
        .unwrap();
    let bytes = std::fs::read(state_path(&config)).unwrap();
    let stored: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        stored["request"],
        serde_json::json!({
            "operation_id": operation,
            "request_sha256": "2f569757eaa65017c385fd1aa737063e485f5c0046f1926cb854a2a89d76ca9e",
            "commands": ["printf 'ran\\n' >> runs"],
            "timeout_s": 2,
            "total_timeout_s": 3,
            "output_limit": 1024,
        })
    );
    recover(&config).unwrap();
    let replay = run_bootstrap(&config, &operation, plan).await.unwrap();
    assert_eq!(replay, first);
    assert_eq!(replay.operation_id, operation);
    assert_eq!(std::fs::read(state_path(&config)).unwrap(), bytes);
    assert_eq!(
        std::fs::read_to_string(config.home.join("runs")).unwrap(),
        "ran\n"
    );
    cleanup(&config);
}

#[tokio::test]
async fn terminal_failure_is_replayed_without_repeating_partial_effects() {
    let config = config("failed-replay");
    let request = request("failed-replay", "printf 'ran\\n' >> runs; false");
    let first = run(&config, &request).await.unwrap_err();
    let replay = run(&config, &request).await.unwrap_err();
    assert_eq!(replay.code, first.code);
    assert_eq!(replay.detail, first.detail);
    assert!(!replay.retryable);
    assert_eq!(
        std::fs::read_to_string(config.home.join("runs")).unwrap(),
        "ran\n"
    );
    cleanup(&config);
}

#[tokio::test]
async fn changed_identity_never_reuses_or_repeats_a_completed_install() {
    let config = config("identity-mismatch");
    let original = request("identity-mismatch", "printf 'ran\\n' >> runs");
    run(&config, &original).await.unwrap();

    let renamed = request("renamed", "printf 'ran\\n' >> runs");
    let changed = request("identity-mismatch", "printf 'changed\\n' >> runs");
    assert_eq!(renamed.request_sha256, original.request_sha256);
    for mismatch in [&renamed, &changed] {
        let error = run(&config, mismatch).await.unwrap_err();
        assert_eq!(error.code, "install_replay_mismatch");
    }
    assert_eq!(
        std::fs::read_to_string(config.home.join("runs")).unwrap(),
        "ran\n"
    );
    cleanup(&config);
}

#[tokio::test]
async fn restarted_started_install_is_indeterminate_and_never_runs() {
    let config = config("indeterminate");
    let request = request("indeterminate", "touch must-not-run");
    let started = InstallRecord::started(&config, &request);
    assert!(crate::install_state::write_initial(&config, &started).unwrap());
    recover(&config).unwrap();

    let error = run(&config, &request).await.unwrap_err();
    assert_eq!(error.code, "install_outcome_unknown");
    assert!(!error.retryable);
    assert!(!config.home.join("must-not-run").exists());
    cleanup(&config);
}

#[tokio::test]
async fn dropping_the_waiter_does_not_cancel_an_admitted_install() {
    let config = config("dropped-waiter");
    let request = request(
        "dropped-waiter",
        "touch started; sleep 0.1; printf 'ran\\n' >> runs",
    );
    let task_config = config.clone();
    let task_request = request.clone();
    let waiter = tokio::spawn(async move { run(&task_config, &task_request).await });
    wait_for(&config.home.join("started")).await;
    waiter.abort();
    wait_for(&config.home.join("runs")).await;
    wait_for_completion(&config).await;

    let replay = run(&config, &request).await.unwrap();
    assert_eq!(replay.operation_id, request.operation_id);
    assert_eq!(
        std::fs::read_to_string(config.home.join("runs")).unwrap(),
        "ran\n"
    );
    cleanup(&config);
}

#[test]
fn corrupt_journal_fails_closed_during_recovery() {
    let config = config("corrupt");
    let directory = config.checkpoint_root.join("runtime-state");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("install-v2.json"), b"{truncated").unwrap();
    let error = recover(&config).unwrap_err();
    assert_eq!(error.code, "install_state_invalid");
    cleanup(&config);
}

#[test]
fn completed_record_with_semantically_invalid_receipt_is_corrupt() {
    let config = config("invalid-receipt");
    let request = request("invalid-receipt", "true");
    let receipt = InstallCompletion {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        commands: Vec::new(),
    };
    let record = InstallRecord::completed(&config, &request, receipt);
    std::fs::create_dir_all(state_directory(&config)).unwrap();
    std::fs::write(state_path(&config), serde_json::to_vec(&record).unwrap()).unwrap();

    let error = recover(&config).unwrap_err();
    assert_eq!(error.code, "install_state_invalid");
    assert!(error.detail.contains("invalid receipt"));
    cleanup(&config);
}

#[test]
fn retryable_failure_cannot_be_stored_as_a_terminal_install_outcome() {
    let config = config("retryable-terminal");
    let request = request("retryable-terminal", "true");
    let retryable = RuntimeError::unavailable("install_execution_failed", "temporary failure");
    let record = InstallRecord::failed(&config, &request, &retryable);
    std::fs::create_dir_all(state_directory(&config)).unwrap();
    std::fs::write(state_path(&config), serde_json::to_vec(&record).unwrap()).unwrap();

    let error = recover(&config).unwrap_err();
    assert_eq!(error.code, "install_state_invalid");
    assert!(error.detail.contains("invalid terminal failure"));
    cleanup(&config);
}

#[test]
fn install_state_directory_iteration_is_bounded() {
    let config = config("entry-bound");
    let request = request("entry-bound", "true");
    let record = InstallRecord::started(&config, &request);
    let bytes = serde_json::to_vec(&record).unwrap();
    let directory = state_directory(&config);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(state_path(&config), &bytes).unwrap();
    for index in 0..32 {
        std::fs::write(directory.join(format!(".install-1-{index}.tmp")), &bytes).unwrap();
    }

    let error = recover(&config).unwrap_err();
    assert_eq!(error.code, "install_state_invalid");
    assert!(error.detail.contains("too many entries"));
    cleanup(&config);
}

#[test]
fn terminal_install_temp_is_promoted_after_crash_before_rename() {
    let config = config("temp-recovery");
    let request = InstallIntent::new("install-temp-recovery", Vec::new());
    let started = InstallRecord::started(&config, &request);
    assert!(crate::install_state::write_initial(&config, &started).unwrap());
    let receipt = InstallCompletion {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        commands: Vec::new(),
    };
    let completed = InstallRecord::completed(&config, &request, receipt);
    let temporary = state_directory(&config).join(".install-crash.tmp");
    std::fs::write(&temporary, serde_json::to_vec(&completed).unwrap()).unwrap();

    assert_eq!(recover(&config).unwrap(), RecoveryState::Completed);
    assert!(!temporary.exists());
    assert!(matches!(
        crate::install_state::load(&config).unwrap(),
        Some(InstallRecord::Completed { .. })
    ));
    cleanup(&config);
}

#[tokio::test]
async fn unpublished_install_records_recover_without_replaying_uncertain_commands() {
    let config = config("torn-publication");
    let request = request("torn-publication", "touch must-not-run");
    let started = InstallRecord::started(&config, &request);
    let directory = config.checkpoint_root.join(".install-publication");
    std::fs::create_dir_all(&directory).unwrap();
    let write_prefix = |record: &InstallRecord| {
        use sha2::{Digest as _, Sha256};
        let bytes = serde_json::to_vec(record).unwrap();
        let path = directory.join(format!("{:x}.partial", Sha256::digest(&bytes)));
        std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
        path
    };
    let interrupted_intent = write_prefix(&started);
    assert!(!state_path(&config).exists());
    assert_eq!(recover(&config).unwrap(), RecoveryState::Absent);
    assert!(crate::install_state::write_initial(&config, &started).unwrap());
    assert!(!interrupted_intent.exists());
    assert_eq!(
        crate::install_state::inspect(&config).unwrap(),
        Some(started)
    );

    let failure = RuntimeError::rejected("command_failed", "fixture");
    let terminal = InstallRecord::failed(&config, &request, &failure);
    write_prefix(&terminal);
    // Older writers used the recovery-visible replacement path directly.
    use sha2::{Digest as _, Sha256};
    let key = Sha256::digest(request.operation_id.as_bytes());
    let legacy = state_directory(&config).join(format!(".install-{key:x}.tmp"));
    std::fs::write(&legacy, b"{\"state\":\"failed\"").unwrap();
    assert_eq!(recover(&config).unwrap(), RecoveryState::Terminal);
    assert!(!legacy.exists());
    let refused = run(&config, &request).await.unwrap_err();
    assert_eq!(refused.code, "install_outcome_unknown");
    assert!(!config.home.join("must-not-run").exists());
    cleanup(&config);
}

#[cfg(unix)]
#[test]
fn install_state_read_does_not_follow_the_canonical_symlink() {
    let config = config("no-follow");
    let request = request("no-follow", "true");
    let started = InstallRecord::started(&config, &request);
    assert!(crate::install_state::write_initial(&config, &started).unwrap());
    let outside = config.checkpoint_root.join("outside-install.json");
    std::fs::rename(state_path(&config), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, state_path(&config)).unwrap();

    let error = recover(&config).unwrap_err();
    assert!(matches!(
        error.code.as_str(),
        "install_state_invalid" | "install_state_unavailable"
    ));
    cleanup(&config);
}

#[test]
fn renamed_install_record_is_rejected_instead_of_ignored() {
    let config = config("renamed");
    let request = request("renamed", "true");
    let started = InstallRecord::started(&config, &request);
    assert!(crate::install_state::write_initial(&config, &started).unwrap());
    std::fs::rename(
        state_path(&config),
        state_directory(&config).join("install-renamed.json"),
    )
    .unwrap();

    let error = recover(&config).unwrap_err();
    assert_eq!(error.code, "install_state_invalid");
    assert!(error.detail.contains("unknown file"));
    cleanup(&config);
}

async fn wait_for(path: &Path) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("install side effect appeared");
}

async fn wait_for_completion(config: &RuntimeConfig) {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if matches!(
                crate::install_state::load(config),
                Ok(Some(InstallRecord::Completed { .. }))
            ) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("install outcome became durable");
}
