use super::*;
use crate::{
    mutation_journal::Operation,
    mutation_store::{Begin, Store},
};

#[tokio::test]
async fn active_upgrade_preparation_requires_exchange_evidence() {
    let (config, request) = fixture(true).await;
    let parent = root(&config, &request).unwrap();
    let default_stage = staging(&parent, &request);
    retention::prepare(&default_stage).unwrap();
    let evidence = Stage::evidence(&config, &request);
    let stage = Stage::reserve(
        &config,
        &evidence,
        default_stage.parent().unwrap(),
        &request.request_sha256,
    )
    .unwrap();
    let target = tree::directory(&parent.join(&request.skill.id)).unwrap();
    crate::agent_skill_install::write_receipt(
        &target,
        &AgentSkillInstallReceipt::from_request(&request),
    )
    .unwrap();
    assert!(install(&config, &reqwest::Client::new(), &request)
        .await
        .is_err());
    assert!(stage.path.is_dir() && evidence.is_file());
    cleanup(&config);
}

#[tokio::test]
async fn upgrade_refuses_a_foreign_marker_after_failed_preparation_cleanup() {
    let (config, request) = fixture(true).await;
    let evidence = Stage::evidence(&config, &request);
    let proof = proof_path(&config, &request).unwrap();
    let parent = root(&config, &request).unwrap();
    let stage = staging(&parent, &request);
    let client = reqwest::Client::new();
    FAULTS
        .lock()
        .unwrap()
        .insert(config.state_root.clone(), "receipt_staged");
    assert_eq!(
        install(&config, &client, &request).await.unwrap_err().code,
        "injected_crash"
    );
    assert!(!stage.exists() && !evidence.exists() && !proof.exists());
    assert!(evidence.with_extension("started").is_file());
    assert!(proof.with_extension("attempt-1").is_file());

    let target = parent.join(&request.skill.id);
    let held = tree::directory(&target).unwrap();
    crate::agent_skill_install::write_receipt(
        &held,
        &AgentSkillInstallReceipt::from_request(&request),
    )
    .unwrap();
    assert!(install(&config, &client, &request).await.is_err());
    // Retained attempts predate the standalone preparation witness.
    std::fs::remove_file(evidence.with_extension("started")).unwrap();
    assert!(install(&config, &client, &request).await.is_err());
    tree::require_child(&tree::directory(&parent).unwrap(), &request.skill.id, &held).unwrap();
    assert_eq!(
        std::fs::read(target.join("SKILL.md")).unwrap(),
        b"# Research 1.0\n"
    );
    assert!(proof.with_extension("attempt-1").is_file());
    cleanup(&config);
}

#[tokio::test]
async fn predecessor_exchange_replays_after_lost_reply_with_its_original_proof() {
    for (case, retain_previous) in [
        ("retained", true),
        ("reclaimed", false),
        ("installed_edit", true),
        ("displaced_edit", true),
        ("missing_stage", true),
    ] {
        assert_predecessor_recovery(case, retain_previous).await;
    }
}

#[tokio::test]
async fn predecessor_indeterminate_exchange_keeps_evidence() {
    for case in [
        "owner_edits",
        "damaged_proof",
        "missing_proof",
        "missing_attempt",
        "copied_receipt",
        "malformed_staged_receipt",
        "installed_edit_without_stage",
        "unexplained_missing_stage",
    ] {
        assert_predecessor_recovery(case, true).await;
    }
}

#[tokio::test]
async fn predecessor_interrupted_preparation_remains_started_across_restarts() {
    for case in [
        "interrupted",
        "interrupted_with_owner_edit",
        "interrupted_with_collision",
    ] {
        assert_predecessor_recovery(case, false).await;
    }
}

#[tokio::test]
async fn predecessor_preproof_preparation_verifies_the_previous_archive_before_retrying() {
    for profile in [true, false] {
        for boundary in [
            "previous_extracted",
            "new_extracted",
            "receipt_staged",
            "changed_original",
        ] {
            let (config, request) = fixture(profile).await;
            let parent = root(&config, &request).unwrap();
            let target = parent.join(&request.skill.id);
            let stage = staging(&parent, &request);
            let proof = proof_path(&config, &request).unwrap();
            let original = request.upgrade.as_ref().unwrap();
            let receipt = AgentSkillInstallReceipt::from_request(&request);
            let client = reqwest::Client::new();
            let note = target.join("owner-note");
            std::fs::write(&note, b"owner data through retry").unwrap();
            preparation::begin(&proof, &request).unwrap();
            std::fs::create_dir_all(&stage).unwrap();
            crate::skills::install_prepared(
                &config,
                &client,
                &original.previous,
                &stage.join("previous"),
            )
            .await
            .unwrap();
            if boundary != "previous_extracted" {
                crate::skills::install_prepared(
                    &config,
                    &client,
                    &request.skill,
                    &stage.join("new"),
                )
                .await
                .unwrap();
            }
            if matches!(boundary, "receipt_staged" | "changed_original") {
                crate::agent_skill_install::write_receipt(
                    &tree::directory(&stage.join("new")).unwrap(),
                    &receipt,
                )
                .unwrap();
            }
            if boundary == "changed_original" {
                // Even a matching staged comparison must not override the exact archive.
                std::fs::write(target.join("SKILL.md"), b"owner changed the original").unwrap();
                std::fs::write(
                    stage.join("previous/SKILL.md"),
                    b"owner changed the original",
                )
                .unwrap();
            }
            let stage_before = tree::directory(&stage).unwrap();
            let operation = Operation::install_agent_skill(&request);
            let store = Store::new(config.clone(), None);
            store
                .admit(1, std::slice::from_ref(&operation))
                .await
                .unwrap();
            assert!(matches!(
                store
                    .begin::<AgentSkillInstallReceipt>(&operation)
                    .await
                    .unwrap(),
                Begin::New(_)
            ));
            drop(store);

            let supervisor = restart_supervisor(&config).await;
            let store = Store::new(config.clone(), None);
            if boundary == "changed_original" {
                retry_started_upgrade(&store, &operation, &config, &request).await;
                assert!(
                    matches!(store.begin::<AgentSkillInstallReceipt>(&operation).await.unwrap(), Begin::Failed(error) if !error.retryable && error.code == "agent_skill_upgrade_recovery_conflict")
                );
                assert_eq!(
                    std::fs::read(target.join("SKILL.md")).unwrap(),
                    b"owner changed the original"
                );
                assert_eq!(
                    std::fs::read(stage.join("previous/SKILL.md")).unwrap(),
                    b"owner changed the original"
                );
                tree::require_directory(&tree::directory(&stage).unwrap(), &stage_before).unwrap();
            } else {
                let error = install(&config, &client, &request).await.unwrap_err();
                assert!(
                    error.retryable && error.code == "agent_skill_upgrade_unavailable",
                    "{boundary}: {error:?}"
                );
                assert!(matches!(
                    store
                        .begin::<AgentSkillInstallReceipt>(&operation)
                        .await
                        .unwrap(),
                    Begin::Started(_)
                ));
                assert_eq!(
                    std::fs::read(target.join("SKILL.md")).unwrap(),
                    b"# Research 1.0\n"
                );
                assert!(!stage.exists());
                let isolated =
                    stage.with_file_name(format!("{}-interrupted", request.request_sha256));
                tree::require_directory(&tree::directory(&isolated).unwrap(), &stage_before)
                    .unwrap();
            }
            assert!(!proof.exists());
            assert!(proof.with_extension("attempt-1").is_file());
            assert_eq!(
                tree::read_receipt(&tree::directory(&target).unwrap()).unwrap(),
                original.previous_receipt
            );
            assert_eq!(std::fs::read(&note).unwrap(), b"owner data through retry");
            drop(store);
            drop(supervisor);
            if boundary != "changed_original" {
                let supervisor = restart_supervisor(&config).await;
                let store = Store::new(config.clone(), None);
                retry_started_upgrade(&store, &operation, &config, &request).await;
                assert!(
                    matches!(store.begin::<AgentSkillInstallReceipt>(&operation).await.unwrap(), Begin::Completed(replayed) if replayed == receipt)
                );
                assert_eq!(
                    std::fs::read(target.join("SKILL.md")).unwrap(),
                    b"# Research 1.1\n"
                );
                assert_eq!(
                    std::fs::read(stage.join("new/owner-note")).unwrap(),
                    b"owner data through retry"
                );
                drop(store);
                drop(supervisor);
            }
            cleanup(&config);
        }
    }
}

async fn assert_predecessor_recovery(case: &str, retain_previous: bool) {
    let owner_edited = matches!(
        case,
        "installed_edit" | "owner_edits" | "damaged_proof" | "installed_edit_without_stage"
    );
    let stage_removed = matches!(
        case,
        "reclaimed"
            | "missing_stage"
            | "installed_edit_without_stage"
            | "unexplained_missing_stage"
    );
    let interrupted = case.starts_with("interrupted");
    let exchanged = !(interrupted
        || matches!(
            case,
            "copied_receipt" | "malformed_staged_receipt" | "unexplained_missing_stage"
        ));
    let completed = matches!(
        case,
        "retained" | "reclaimed" | "installed_edit" | "displaced_edit" | "missing_stage"
    );
    let (config, request) = fixture(true).await;
    let parent = root(&config, &request).unwrap();
    let target = parent.join(&request.skill.id);
    let stage = staging(&parent, &request);
    let proof = proof_path(&config, &request).unwrap();
    let reservation = Stage::evidence(&config, &request);
    let receipt = AgentSkillInstallReceipt::from_request(&request);
    if retain_previous {
        std::fs::write(
            target.join("existing-note"),
            b"retain owner's original file",
        )
        .unwrap();
    }
    let archives = reqwest::Client::new();
    std::fs::create_dir_all(&stage).unwrap();
    let previous = &request.upgrade.as_ref().unwrap().previous;
    crate::skills::install_prepared(&config, &archives, previous, &stage.join("previous"))
        .await
        .unwrap();
    crate::skills::install_prepared(&config, &archives, &request.skill, &stage.join("new"))
        .await
        .unwrap();
    let installed = tree::directory(&target).unwrap();
    let staged = tree::directory(&stage).unwrap();
    let candidate = tree::child_directory(&staged, "new").unwrap();
    let comparison = tree::child_directory(&staged, "previous").unwrap();
    let (previous_tree, _) = tree::prove_previous(&comparison, &installed, None).unwrap();
    assert_eq!(previous_tree.has_extra, retain_previous);
    let old_tree = previous_tree.digest();
    let new_tree = tree::digest_open(&candidate, None).unwrap();
    let legacy_proof = serde_json::to_vec(&serde_json::json!({
        "request_sha256": request.request_sha256,
        "previous_tree": old_tree,
        "new_tree": new_tree,
        "retain_previous": retain_previous,
    }))
    .unwrap();
    preparation::begin(&proof, &request).unwrap();
    crate::agent_skill_install::write_receipt(&candidate, &receipt).unwrap();
    crate::agent_skill_install::publish_record(&proof, &legacy_proof).unwrap();

    let target_skill = target.join("SKILL.md");
    let original_skill = std::fs::read(&target_skill).unwrap();
    std::fs::copy(stage.join("new/SKILL.md"), &target_skill).unwrap();
    if retain_previous {
        std::fs::remove_file(target.join("existing-note")).unwrap();
    }
    crate::agent_skill_install::write_receipt(&installed, &receipt).unwrap();
    assert_eq!(
        tree::digest_open(&tree::directory(&target).unwrap(), Some(&receipt)).unwrap(),
        new_tree
    );
    let refused = install(&config, &archives, &request).await.unwrap_err();
    assert_eq!(refused.code, "agent_skill_upgrade_recovery_conflict");
    tree::require_child(&staged, "new", &candidate).unwrap();
    let copied_receipt = matches!(case, "copied_receipt" | "malformed_staged_receipt");
    if !copied_receipt {
        std::fs::remove_file(target.join(MARKER)).unwrap();
        std::fs::write(&target_skill, original_skill).unwrap();
        if retain_previous {
            std::fs::write(
                target.join("existing-note"),
                b"retain owner's original file",
            )
            .unwrap();
        }
    }
    if case == "malformed_staged_receipt" {
        std::fs::write(stage.join("new").join(MARKER), b"damaged receipt").unwrap();
    }

    let operation = Operation::install_agent_skill(&request);
    let store = Store::new(config.clone(), None);
    store
        .admit(1, std::slice::from_ref(&operation))
        .await
        .unwrap();
    let Begin::New(ticket) = store
        .begin::<AgentSkillInstallReceipt>(&operation)
        .await
        .unwrap()
    else {
        panic!("new predecessor operation");
    };
    let skills = tree::directory(&parent).unwrap();
    if exchanged {
        tree::exchange(&skills, &staged, &request.skill.id, &installed, &candidate).unwrap();
    }
    if owner_edited {
        std::fs::write(&target_skill, b"owner edit after proof").unwrap();
    }
    let owner_note = stage.join("new/owner-note");
    let displaced_edited = matches!(case, "displaced_edit" | "owner_edits");
    if displaced_edited {
        std::fs::write(&owner_note, b"keep old-tree additions").unwrap();
    }
    if stage_removed {
        std::fs::remove_dir_all(&stage).unwrap();
    }
    if case == "damaged_proof" {
        std::fs::write(&proof, b"changed proof").unwrap();
    }
    if case == "missing_proof" {
        std::fs::remove_file(&proof).unwrap();
    }
    let attempt = proof.with_extension("attempt-1");
    if case == "missing_attempt" {
        std::fs::remove_file(&attempt).unwrap();
    } else {
        assert_eq!(
            std::fs::read(&attempt).unwrap(),
            request.request_sha256.as_bytes()
        );
    }
    let proof_bytes = std::fs::read(&proof).ok();
    if !interrupted {
        std::fs::remove_dir_all(config.state_root.join("warm-skills")).unwrap();
    }
    drop(ticket);
    drop(store);

    assert!(!reservation.with_extension("publication").exists());
    assert!(!reservation.with_extension("started").exists());
    if interrupted {
        assert_predecessor_preparation_retry(
            &config, &request, &operation, case, &proof, &stage, &target,
        )
        .await;
        cleanup(&config);
        return;
    }
    for _ in 0..2 {
        let supervisor = restart_supervisor(&config).await;
        let store = Store::new(config.clone(), None);
        if matches!(
            store
                .begin::<AgentSkillInstallReceipt>(&operation)
                .await
                .unwrap(),
            Begin::Started(_)
        ) {
            retry_started_upgrade(&store, &operation, &config, &request).await;
        }
        let outcome = store
            .begin::<AgentSkillInstallReceipt>(&operation)
            .await
            .unwrap();
        if completed {
            assert!(
                matches!(outcome, Begin::Completed(replayed) if replayed == receipt),
                "{case}"
            );
        } else {
            assert!(
                matches!(outcome, Begin::Failed(error) if !error.retryable && error.code == "agent_skill_upgrade_recovery_conflict"),
                "{case}"
            );
        }
        assert!(store
            .started(&mut Default::default())
            .await
            .unwrap()
            .is_empty());
        drop(store);
        drop(supervisor);
    }
    assert_eq!(
        tree::receipt_matches(&target, &receipt).unwrap(),
        exchanged || copied_receipt
    );
    let (installed, displaced) = if exchanged {
        (&candidate, &installed)
    } else {
        (&installed, &candidate)
    };
    tree::require_child(&skills, &request.skill.id, installed).unwrap();
    assert_eq!(std::fs::read(&proof).ok(), proof_bytes);
    if !stage_removed {
        tree::require_child(&staged, "new", displaced).unwrap();
        if retain_previous && exchanged {
            assert_eq!(
                std::fs::read(stage.join("new/existing-note")).unwrap(),
                b"retain owner's original file"
            );
        }
    }
    if owner_edited {
        assert_eq!(
            std::fs::read(target_skill).unwrap(),
            b"owner edit after proof"
        );
    }
    if displaced_edited {
        assert_eq!(
            std::fs::read(owner_note).unwrap(),
            b"keep old-tree additions"
        );
    }
    cleanup(&config);
}

async fn restart_supervisor(
    config: &RuntimeConfig,
) -> std::sync::Arc<crate::supervisor::Supervisor> {
    crate::supervisor::Supervisor::start(
        config.clone(),
        crate::writer_fence::SupervisorBoundary::default(),
    )
    .await
    .unwrap()
}

async fn assert_predecessor_preparation_retry(
    config: &RuntimeConfig,
    request: &AgentSkillInstallRequest,
    operation: &Operation,
    case: &str,
    proof: &Path,
    stage: &Path,
    target: &Path,
) {
    let client = reqwest::Client::new();
    let occupied = stage.with_file_name(format!("{}-interrupted", request.request_sha256));
    let retained = if case == "interrupted_with_collision" {
        std::fs::create_dir(&occupied).unwrap();
        std::fs::write(
            occupied.join("owner-note"),
            b"owner's existing isolation name",
        )
        .unwrap();
        stage.with_file_name(format!("{}-interrupted-1", request.request_sha256))
    } else {
        occupied.clone()
    };
    let isolation = proof.with_extension("interrupted-stage");
    let original_proof = std::fs::read(proof).unwrap();
    let original_stage = tree::directory(stage).unwrap();
    FAULTS
        .lock()
        .unwrap()
        .insert(config.state_root.clone(), "predecessor_stage_isolated");
    for crash in [true, false] {
        let supervisor = restart_supervisor(config).await;
        let store = Store::new(config.clone(), None);
        let Begin::Started(ticket) = store
            .begin::<AgentSkillInstallReceipt>(operation)
            .await
            .unwrap()
        else {
            panic!("interrupted preparation must remain Started");
        };
        let error = install(config, &client, request).await.unwrap_err();
        assert!(error.retryable, "{error:?}");
        drop(ticket);
        assert!(matches!(
            store
                .begin::<AgentSkillInstallReceipt>(operation)
                .await
                .unwrap(),
            Begin::Started(_)
        ));
        assert_eq!(
            store.started(&mut Default::default()).await.unwrap().len(),
            1
        );
        assert_eq!(
            std::fs::read(target.join("SKILL.md")).unwrap(),
            b"# Research 1.0\n"
        );
        assert!(!target.join(MARKER).exists());
        assert!(!stage.exists());
        assert!(!Stage::evidence(config, request).exists());
        if case == "interrupted_with_collision" {
            assert_eq!(
                std::fs::read(occupied.join("owner-note")).unwrap(),
                b"owner's existing isolation name"
            );
        }
        if crash {
            assert_eq!(error.code, "injected_crash");
            assert_eq!(std::fs::read(proof).unwrap(), original_proof);
            assert!(isolation.is_file());
            tree::require_directory(&tree::directory(&retained).unwrap(), &original_stage).unwrap();
            if case == "interrupted_with_owner_edit" {
                std::fs::write(
                    retained.join("new/owner-note"),
                    b"owner addition after isolation",
                )
                .unwrap();
            }
        } else {
            assert_eq!(error.code, "agent_skill_upgrade_unavailable");
            assert!(!proof.exists() && !isolation.exists());
            assert!(proof.with_extension("attempt-1").is_file());
            if case == "interrupted_with_owner_edit" {
                tree::require_directory(&tree::directory(&retained).unwrap(), &original_stage)
                    .unwrap();
                assert_eq!(
                    std::fs::read(retained.join("new/owner-note")).unwrap(),
                    b"owner addition after isolation"
                );
            } else {
                assert!(!retained.exists());
                // The running supervisor may have reclaimed the queued inode.
                assert!(config.home.join(".trash").is_dir());
            }
        }
        drop(store);
        drop(supervisor);
    }
    let supervisor = restart_supervisor(config).await;
    let store = Store::new(config.clone(), None);
    retry_started_upgrade(&store, operation, config, request).await;
    assert!(matches!(
        store.begin::<AgentSkillInstallReceipt>(operation).await.unwrap(),
        Begin::Completed(receipt) if receipt.matches(request)
    ));
    assert!(store
        .started(&mut Default::default())
        .await
        .unwrap()
        .is_empty());
    drop(store);
    drop(supervisor);
}

#[tokio::test]
async fn published_upgrade_preserves_cleanup_evidence_until_trash_transfer() {
    let (config, request) = fixture(true).await;
    let evidence = Stage::evidence(&config, &request);
    let client = reqwest::Client::new();
    FAULTS
        .lock()
        .unwrap()
        .insert(config.state_root.clone(), "exchanged");
    assert_eq!(
        install(&config, &client, &request).await.unwrap_err().code,
        "injected_crash"
    );

    let proof = proof_path(&config, &request).unwrap();
    let original_proof = std::fs::read(&proof).unwrap();
    let original_reservation = std::fs::read(&evidence).unwrap();
    std::fs::write(&proof, b"invalid").unwrap();
    let recovered = install(&config, &client, &request).await.unwrap();
    assert!(recovered.matches(&request));
    assert_eq!(std::fs::read(&proof).unwrap(), b"invalid");
    assert_eq!(std::fs::read(&evidence).unwrap(), original_reservation);
    std::fs::write(&proof, &original_proof).unwrap();

    std::fs::write(&evidence, b"invalid").unwrap();
    assert!(install(&config, &client, &request).await.is_err());
    assert_eq!(std::fs::read(&evidence).unwrap(), b"invalid");
    std::fs::write(&evidence, &original_reservation).unwrap();

    let trash = config.home.join(".trash");
    std::fs::write(&trash, b"foreign").unwrap();
    let receipt = install(&config, &client, &request).await.unwrap();
    assert_eq!(receipt, recovered);
    assert_eq!(std::fs::read(&trash).unwrap(), b"foreign");
    assert_eq!(std::fs::read(&evidence).unwrap(), original_reservation);
    std::fs::remove_file(&trash).unwrap();
    assert_eq!(install(&config, &client, &request).await.unwrap(), receipt);
    assert!(!evidence.exists());
    assert!(std::fs::read_dir(&trash).unwrap().next().is_some());
    cleanup(&config);
}

#[tokio::test]
async fn upgrade_preparation_recovers_interrupted_attempt_records() {
    for partial_len in [0, 16, 64] {
        let (config, request) = fixture(false).await;
        let evidence = proof_path(&config, &request).unwrap();
        let attempt = evidence.with_extension("attempt-1");
        std::fs::write(&attempt, &request.request_sha256.as_bytes()[..partial_len]).unwrap();
        let receipt = install(&config, &reqwest::Client::new(), &request)
            .await
            .unwrap();
        assert!(receipt.matches(&request));
        assert_eq!(
            std::fs::read(&attempt).unwrap(),
            request.request_sha256.as_bytes()
        );
        assert_eq!(
            evidence.with_extension("attempt-2").exists(),
            partial_len == 64
        );
        cleanup(&config);
    }
}

#[tokio::test]
async fn upgrade_refuses_stage_replaced_during_fetch() {
    let (mut config, request) = fixture(false).await;
    let parent = root(&config, &request).unwrap();
    let stage = staging(&parent, &request);
    let detached = stage.with_file_name("original-stage");
    let (entered, release, server) =
        crate::agent_skill_install::tests::held_archive(&mut config, &request.skill).await;
    let client = reqwest::Client::new();
    let swap = async {
        tokio::time::timeout(std::time::Duration::from_secs(3), entered.notified())
            .await
            .unwrap();
        std::fs::rename(&stage, &detached).unwrap();
        std::fs::create_dir(&stage).unwrap();
        std::fs::write(stage.join("keep"), b"replacement").unwrap();
        release.notify_one();
    };
    let (result, ()) = tokio::join!(install(&config, &client, &request), swap);
    assert!(result.unwrap_err().retryable);
    assert_eq!(
        std::fs::read(parent.join("research/SKILL.md")).unwrap(),
        b"# Research 1.0\n"
    );
    assert_eq!(std::fs::read_dir(&stage).unwrap().count(), 1);
    assert_eq!(std::fs::read(stage.join("keep")).unwrap(), b"replacement");
    release.notify_one();
    assert!(install(&config, &client, &request)
        .await
        .unwrap()
        .matches(&request));
    assert_eq!(
        std::fs::read(parent.join("research/SKILL.md")).unwrap(),
        b"# Research 1.1\n"
    );
    assert_eq!(std::fs::read_dir(&stage).unwrap().count(), 1);
    server.abort();
    cleanup(&config);
}

#[tokio::test]
async fn upgrade_replay_preserves_replaced_comparison_tree_even_with_identical_bytes() {
    let (config, request) = fixture(false).await;
    let parent = root(&config, &request).unwrap();
    let stage = staging(&parent, &request);
    FAULTS
        .lock()
        .unwrap()
        .insert(config.state_root.clone(), "exchanged");
    let client = reqwest::Client::new();
    assert_eq!(
        install(&config, &client, &request).await.unwrap_err().code,
        "injected_crash"
    );
    let comparison = stage.join("previous");
    let detached = stage.with_file_name("original-comparison");
    std::fs::rename(&comparison, &detached).unwrap();
    std::fs::create_dir_all(comparison.join("scripts")).unwrap();
    for name in ["SKILL.md", "scripts/helper.py"] {
        std::fs::copy(detached.join(name), comparison.join(name)).unwrap();
    }
    let receipt = install(&config, &client, &request).await.unwrap();
    assert!(receipt.matches(&request));
    assert_eq!(
        std::fs::read(comparison.join("SKILL.md")).unwrap(),
        b"# Research 1.0\n"
    );
    assert_eq!(
        std::fs::read(comparison.join("scripts/helper.py")).unwrap(),
        b"value = 42\n"
    );
    cleanup(&config);
}

async fn retry_started_upgrade(
    store: &Store,
    operation: &Operation,
    config: &RuntimeConfig,
    request: &AgentSkillInstallRequest,
) {
    let Begin::Started(ticket) = store
        .begin::<AgentSkillInstallReceipt>(operation)
        .await
        .unwrap()
    else {
        panic!("the owner must be able to retry the started upgrade after restart");
    };
    match install(config, &reqwest::Client::new(), request).await {
        Ok(receipt) => ticket.complete(&receipt).await.unwrap(),
        Err(error) if !error.retryable => ticket.fail(&error).await.unwrap(),
        Err(error) => panic!("upgrade recovery did not settle: {error:?}"),
    }
}

#[tokio::test]
async fn restart_settles_each_post_proof_state_without_discarding_conflicting_evidence() {
    for case in [
        "new_receipt",
        "proved_pair",
        "changed_target",
        "missing_candidate",
        "changed_candidate",
        "new_receipt_without_stage",
        "new_receipt_bad_proof",
    ] {
        let (config, request) = fixture(true).await;
        let published = case.starts_with("new_receipt");
        let parent = config.agent_home(request.agent_id.as_str()).join("skills");
        let stage = staging(&parent, &request);
        let target = parent.join("research");
        let operation = Operation::install_agent_skill(&request);
        let store = Store::new(config.clone(), None);
        store
            .admit(1, std::slice::from_ref(&operation))
            .await
            .unwrap();
        let Begin::New(ticket) = store
            .begin::<AgentSkillInstallReceipt>(&operation)
            .await
            .unwrap()
        else {
            panic!("new operation")
        };
        FAULTS.lock().unwrap().insert(
            config.state_root.clone(),
            if published {
                "exchanged"
            } else {
                "proof_published"
            },
        );
        assert_eq!(
            install(&config, &reqwest::Client::new(), &request)
                .await
                .unwrap_err()
                .code,
            "injected_crash"
        );
        drop(ticket);
        if case != "proved_pair" && case != "changed_candidate" {
            std::fs::write(target.join("SKILL.md"), b"owner edit after proof").unwrap();
        }
        if case == "new_receipt" {
            std::fs::write(stage.join("new/owner-note"), b"keep old-tree additions").unwrap();
        }
        if case == "missing_candidate" {
            std::fs::remove_dir_all(stage.join("new")).unwrap();
        }
        if case == "changed_candidate" {
            std::fs::write(stage.join("new/SKILL.md"), b"candidate edit").unwrap();
        }
        if case == "new_receipt_without_stage" {
            std::fs::remove_dir_all(&stage).unwrap();
        }
        let evidence = proof_path(&config, &request).unwrap();
        if case == "new_receipt_bad_proof" {
            std::fs::write(&evidence, b"changed proof").unwrap();
        }
        let proof_bytes = std::fs::read(&evidence).unwrap();
        std::fs::remove_dir_all(config.state_root.join("warm-skills")).unwrap();
        drop(store);
        // Restart preserves the intent. Its owner reenters the upgrade effect.
        let supervisor = crate::supervisor::Supervisor::start(
            config.clone(),
            crate::writer_fence::SupervisorBoundary::default(),
        )
        .await
        .unwrap();
        let store = Store::new(config.clone(), None);
        retry_started_upgrade(&store, &operation, &config, &request).await;
        let outcome = store
            .begin::<AgentSkillInstallReceipt>(&operation)
            .await
            .unwrap();
        if published || case == "proved_pair" {
            assert!(matches!(outcome, Begin::Completed(receipt) if receipt.matches(&request)));
            assert!(tree::receipt_matches(
                &target,
                &AgentSkillInstallReceipt::from_request(&request)
            )
            .unwrap());
        } else {
            assert!(
                matches!(outcome, Begin::Failed(error) if error.code == "agent_skill_upgrade_recovery_conflict" && !error.retryable)
            );
            assert!(stage.join("previous/SKILL.md").exists());
            if case == "changed_target" {
                assert!(stage.join("new/SKILL.md").exists());
            }
            if case == "changed_candidate" {
                assert_eq!(
                    std::fs::read(stage.join("new/SKILL.md")).unwrap(),
                    b"candidate edit"
                );
            }
        }
        assert_eq!(std::fs::read(&evidence).unwrap(), proof_bytes);
        if case != "proved_pair" && case != "changed_candidate" {
            assert_eq!(
                std::fs::read(target.join("SKILL.md")).unwrap(),
                b"owner edit after proof"
            );
        }
        if case == "new_receipt" {
            assert_eq!(
                std::fs::read(stage.join("new/owner-note")).unwrap(),
                b"keep old-tree additions"
            );
        }
        assert!(store
            .started(&mut Default::default())
            .await
            .unwrap()
            .is_empty());
        drop(store);
        drop(supervisor);
        cleanup(&config);
    }
}

#[tokio::test]
async fn preparation_attempts_survive_restart_and_exhaust_before_any_exchange() {
    let (config, request) = fixture(true).await;
    let next_archive = config
        .state_root
        .join("warm-skills")
        .join(&request.skill.archive_sha256);
    let archive = std::fs::read(&next_archive).unwrap();
    std::fs::remove_file(&next_archive).unwrap();
    let operation = Operation::install_agent_skill(&request);
    let store = Store::new(config.clone(), None);
    store
        .admit(1, std::slice::from_ref(&operation))
        .await
        .unwrap();
    let Begin::New(ticket) = store
        .begin::<AgentSkillInstallReceipt>(&operation)
        .await
        .unwrap()
    else {
        panic!("new operation")
    };
    for attempt in
        1..=cma_runtime_wire::agent_skill_install::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS
    {
        let error = install(&config.clone(), &reqwest::Client::new(), &request)
            .await
            .unwrap_err();
        if attempt
            < cma_runtime_wire::agent_skill_install::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS
        {
            assert!(error.retryable);
        } else {
            assert_eq!(error.code, "agent_skill_upgrade_preparation_exhausted");
            assert!(!error.retryable);
        }
    }
    // Lose the terminal reply before its journal commit. The owner retry must
    // still fail this exact operation even if the archive is available again.
    drop(ticket);
    drop(store);
    std::fs::write(next_archive, archive).unwrap();
    let supervisor = crate::supervisor::Supervisor::start(
        config.clone(),
        crate::writer_fence::SupervisorBoundary::default(),
    )
    .await
    .unwrap();
    let store = Store::new(config.clone(), None);
    retry_started_upgrade(&store, &operation, &config, &request).await;
    assert!(
        matches!(store.begin::<AgentSkillInstallReceipt>(&operation).await.unwrap(), Begin::Failed(error) if error.code == "agent_skill_upgrade_preparation_exhausted")
    );
    assert!(store
        .started(&mut Default::default())
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        std::fs::read_to_string(
            config
                .agent_home(request.agent_id.as_str())
                .join("skills/research/SKILL.md")
        )
        .unwrap(),
        "# Research 1.0\n"
    );
    drop(store);
    drop(supervisor);
    let mut retry = request.clone();
    retry.upgrade.as_mut().unwrap().sequence += 1;
    retry.operation_id = retry.expected_operation_id();
    retry.request_sha256 = retry.computed_sha256();
    assert!(install(&config, &reqwest::Client::new(), &retry)
        .await
        .unwrap()
        .matches(&retry));
    cleanup(&config);
}

#[tokio::test]
async fn reproducible_trees_do_not_consume_retention_after_more_than_thirty_two_upgrades() {
    for profile in [true, false] {
        let (config, mut request) = fixture(profile).await;
        let parent = config.agent_home(request.agent_id.as_str()).join("skills");
        for index in 0..36 {
            let receipt = install(&config, &reqwest::Client::new(), &request)
                .await
                .unwrap();
            assert!(!staging(&parent, &request).exists());
            assert!(install(&config, &reqwest::Client::new(), &request)
                .await
                .unwrap()
                .matches(&request));
            request = AgentSkillInstallRequest::upgrade(
                request.agent_id.clone(),
                skill(&config, &format!("version-{index}")),
                request.skill.clone(),
                Some(receipt),
                index + 3,
            );
        }
        cleanup(&config);
    }
}

#[tokio::test]
async fn legacy_proof_without_retention_policy_never_deletes_unclassified_old_content() {
    let (config, request) = fixture(true).await;
    let parent = config.agent_home(request.agent_id.as_str()).join("skills");
    std::fs::write(parent.join("research/owner-note"), b"legacy retained data").unwrap();
    FAULTS
        .lock()
        .unwrap()
        .insert(config.state_root.clone(), "proof_published");
    assert_eq!(
        install(&config, &reqwest::Client::new(), &request)
            .await
            .unwrap_err()
            .code,
        "injected_crash"
    );
    let path = proof_path(&config, &request).unwrap();
    let mut proof: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    proof.as_object_mut().unwrap().remove("retain_previous");
    std::fs::write(&path, serde_json::to_vec(&proof).unwrap()).unwrap();
    assert!(install(&config, &reqwest::Client::new(), &request)
        .await
        .unwrap()
        .matches(&request));
    assert_eq!(
        std::fs::read(staging(&parent, &request).join("new/owner-note")).unwrap(),
        b"legacy retained data"
    );
    cleanup(&config);
}

#[tokio::test]
async fn missing_proof_after_publication_cannot_turn_the_spent_preparation_budget_into_failure() {
    let (config, request) = fixture(true).await;
    let evidence = proof_path(&config, &request).unwrap();
    for _ in 1..cma_runtime_wire::agent_skill_install::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS
    {
        preparation::begin(&evidence, &request).unwrap();
    }
    FAULTS
        .lock()
        .unwrap()
        .insert(config.state_root.clone(), "exchanged");
    assert_eq!(
        install(&config, &reqwest::Client::new(), &request)
            .await
            .unwrap_err()
            .code,
        "injected_crash"
    );
    std::fs::remove_file(evidence).unwrap();
    FAULTS
        .lock()
        .unwrap()
        .insert(config.state_root.clone(), "exchange_synced");
    let error = install(&config, &reqwest::Client::new(), &request)
        .await
        .unwrap_err();
    assert_eq!(error.code, "injected_crash");
    assert!(error.retryable);
    assert!(install(&config, &reqwest::Client::new(), &request)
        .await
        .unwrap()
        .matches(&request));
    cleanup(&config);
}
