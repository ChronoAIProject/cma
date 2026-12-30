use super::*;
use sha2::{Digest, Sha256};
pub(crate) fn fixture() -> (RuntimeConfig, AgentSkillInstallRequest) {
    let base = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-live-skill-{}", uuid::Uuid::new_v4()));
    let config = RuntimeConfig::for_test(base);
    let mut bytes = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut bytes);
        zip.start_file("SKILL.md", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"# Added skill\n").unwrap();
        zip.finish().unwrap();
    }
    let bytes = bytes.into_inner();
    let archive = cma_runtime_wire::agent::SkillArchive {
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        bytes,
    };
    crate::skills::cache_archive(&config, &archive).unwrap();
    let request = AgentSkillInstallRequest::new(
        cma_runtime_wire::agent::AgentSlot::new("agent-one"),
        cma_runtime_wire::agent::AgentSkill {
            id: "research".into(),
            name: Some("Research".into()),
            version: Some("1.0".into()),
            archive_sha256: archive.sha256,
            source_url: "https://unreachable.invalid/api/v1/skills/research/versions/1.0/download"
                .into(),
        },
    );
    let home = config.agent_home(request.agent_id.as_str());
    std::fs::create_dir_all(home.join("skills/existing")).unwrap();
    std::fs::write(home.join("skills/existing/SKILL.md"), "existing content").unwrap();
    std::fs::write(home.join("AGENTS.md"), "preserve instructions").unwrap();
    (config, request)
}
pub(crate) fn cleanup(config: &RuntimeConfig) {
    std::fs::remove_dir_all(&config.home).unwrap();
    std::fs::remove_dir_all(&config.state_root).unwrap();
}

pub(crate) async fn held_archive(
    config: &mut RuntimeConfig,
    skill: &cma_runtime_wire::agent::AgentSkill,
) -> (
    std::sync::Arc<tokio::sync::Notify>,
    std::sync::Arc<tokio::sync::Notify>,
    tokio::task::JoinHandle<()>,
) {
    use std::sync::Arc;
    use tokio::sync::Notify;
    let archive = config
        .state_root
        .join("warm-skills")
        .join(&skill.archive_sha256);
    let bytes = std::fs::read(&archive).unwrap();
    std::fs::remove_file(archive).unwrap();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let handler = {
        let entered = entered.clone();
        let release = release.clone();
        move || {
            let (entered, release, bytes) = (entered.clone(), release.clone(), bytes.clone());
            async move {
                entered.notify_one();
                release.notified().await;
                bytes
            }
        }
    };
    let app = axum::Router::new().fallback(axum::routing::get(handler));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    config.nyxid_url = Some(format!("http://{}", listener.local_addr().unwrap()));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (entered, release, server)
}

#[tokio::test]
async fn plain_install_refuses_stage_replaced_during_fetch() {
    let (mut config, request) = fixture();
    let parent = root(&config, &request).unwrap();
    let stage = parent.join(format!(".cma-skill-{}", request.request_sha256));
    let detached = parent.join("original-stage");
    let (entered, release, server) = held_archive(&mut config, &request.skill).await;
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
    assert!(!parent.join(&request.skill.id).exists());
    assert_eq!(std::fs::read_dir(&stage).unwrap().count(), 1);
    assert_eq!(std::fs::read(stage.join("keep")).unwrap(), b"replacement");
    release.notify_one();
    assert!(install(&config, &client, &request)
        .await
        .unwrap()
        .matches(&request));
    assert_eq!(std::fs::read_dir(&stage).unwrap().count(), 1);
    server.abort();
    cleanup(&config);
}

#[tokio::test]
async fn plain_install_refuses_a_foreign_marker_after_failed_preparation_cleanup() {
    let (config, request) = fixture();
    let parent = root(&config, &request).unwrap();
    let evidence = Stage::evidence(&config, &request);
    let stage = parent.join(format!(".cma-skill-{}", request.request_sha256));
    let marker = stage.join("candidate").join(MARKER);
    let client = reqwest::Client::new();
    let check = || {
        if marker.is_file() {
            Err(RuntimeError::unavailable(
                "injected_refusal",
                "before publication",
            ))
        } else {
            Ok(())
        }
    };
    assert_eq!(
        install_guarded(&config, &client, &request, &check)
            .await
            .unwrap_err()
            .code,
        "injected_refusal"
    );
    assert!(!stage.exists() && !evidence.exists());
    assert!(evidence.with_extension("started").is_file());
    assert!(!evidence.with_extension("publication").exists());

    let target = parent.join(&request.skill.id);
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("SKILL.md"), b"foreign").unwrap();
    let held = tree::directory(&target).unwrap();
    write_receipt(&held, &AgentSkillInstallReceipt::from_request(&request)).unwrap();
    assert!(install(&config, &client, &request).await.is_err());
    tree::require_child(&tree::directory(&parent).unwrap(), &request.skill.id, &held).unwrap();
    assert_eq!(std::fs::read(target.join("SKILL.md")).unwrap(), b"foreign");
    assert!(evidence.with_extension("started").is_file());
    cleanup(&config);
}

#[tokio::test]
async fn plain_install_reclaims_its_reservation_and_preserves_replacements() {
    let (config, mut request) = fixture();
    request.skill.version = None;
    request.request_sha256 = request.computed_sha256();
    let parent = root(&config, &request).unwrap();
    let prefix = format!(".cma-skill-{}", request.request_sha256);
    let foreign = parent.join(&prefix);
    std::fs::create_dir(&foreign).unwrap();
    std::fs::write(foreign.join("owner"), b"retain").unwrap();
    let evidence = Stage::evidence(&config, &request);
    let client = reqwest::Client::new();
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let reject_publication = || {
        if calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .is_multiple_of(2)
        {
            Ok(())
        } else {
            Err(rejected("home changed"))
        }
    };
    for _ in 0..3 {
        assert!(
            install_guarded(&config, &client, &request, &reject_publication)
                .await
                .is_err()
        );
        assert!(!evidence.exists());
        assert!(!parent.join(format!("{prefix}-1")).exists());
    }
    let interrupted = Stage::reserve(&config, &evidence, &parent, &prefix).unwrap();
    std::fs::write(interrupted.path.join("partial"), b"unrecorded").unwrap();
    let receipt = install(&config, &client, &request).await.unwrap();
    assert_eq!(
        std::fs::read(interrupted.path.join("partial")).unwrap(),
        b"unrecorded"
    );

    let lost_reply = Stage::reserve(&config, &evidence, &parent, &prefix).unwrap();
    std::fs::rename(&lost_reply.path, parent.join("moved-stage")).unwrap();
    std::fs::create_dir(&lost_reply.path).unwrap();
    std::fs::write(lost_reply.path.join("owner"), b"replacement").unwrap();
    assert_eq!(install(&config, &client, &request).await.unwrap(), receipt);
    assert_eq!(
        std::fs::read(lost_reply.path.join("owner")).unwrap(),
        b"replacement"
    );
    assert_eq!(std::fs::read(foreign.join("owner")).unwrap(), b"retain");
    cleanup(&config);
}

#[tokio::test]
async fn stage_search_makes_bounded_durable_progress() {
    use crate::agent_attachment::{staging_name, STAGING_PROBES};
    let (config, request) = fixture();
    let parent = root(&config, &request).unwrap();
    let prefix = format!(".cma-skill-{}", request.request_sha256);
    let evidence = Stage::evidence(&config, &request);
    for attempt in 0..STAGING_PROBES {
        std::fs::create_dir(parent.join(staging_name(&prefix, attempt))).unwrap();
    }
    let refused = Stage::reserve(&config, &evidence, &parent, &prefix)
        .err()
        .unwrap();
    assert!(refused.retryable);
    let stage = Stage::reserve(&config, &evidence, &parent, &prefix).unwrap();
    assert_eq!(
        stage.path,
        parent.join(staging_name(&prefix, STAGING_PROBES))
    );
    stage.clean(&evidence).unwrap();
    for attempt in 0..STAGING_PROBES {
        assert!(parent.join(staging_name(&prefix, attempt)).is_dir());
    }
    assert!(!stage.path.exists());
    cleanup(&config);
}

#[tokio::test]
async fn plain_replay_requires_the_published_directory() {
    let (config, request) = fixture();
    let receipt = install(&config, &reqwest::Client::new(), &request)
        .await
        .unwrap();
    let parent = root(&config, &request).unwrap();
    let target = parent.join(&request.skill.id);
    let marker = std::fs::read(target.join(MARKER)).unwrap();
    let retained = parent.join("retained");
    std::fs::rename(&target, &retained).unwrap();
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join(MARKER), marker).unwrap();
    std::fs::write(target.join("owner-note"), b"keep").unwrap();
    assert!(recover(&config, &request).is_err());
    assert!(install(&config, &reqwest::Client::new(), &request)
        .await
        .is_err());
    assert_eq!(std::fs::read(target.join("owner-note")).unwrap(), b"keep");
    std::fs::rename(&target, parent.join("replacement")).unwrap();
    std::fs::rename(&retained, &target).unwrap();
    assert_eq!(recover(&config, &request).unwrap(), Some(receipt));
    cleanup(&config);
}

#[tokio::test]
async fn cleanup_preserves_unrecorded_scratch_and_candidate_entries() {
    let (config, request) = fixture();
    let parent = root(&config, &request).unwrap();
    let prefix = format!(".cma-skill-{}", request.request_sha256);
    let evidence = Stage::evidence(&config, &request);
    let stage = Stage::reserve(&config, &evidence, &parent, &prefix).unwrap();
    let scratch = config.state_root.join(stage.extraction_name());
    let isolated = config
        .state_root
        .join(format!("{}-cleanup", stage.extraction_name()));
    for foreign in [&scratch, &isolated] {
        std::fs::create_dir(foreign).unwrap();
        std::fs::write(foreign.join("keep"), b"foreign").unwrap();
    }
    assert!(crate::agent_skill_upgrade::install_staged_archive(
        &config,
        &reqwest::Client::new(),
        &request.skill,
        &stage,
        "candidate",
        &|| Ok(()),
    )
    .await
    .is_err());
    let candidate = stage.path.join("candidate");
    std::fs::create_dir(&candidate).unwrap();
    std::fs::write(candidate.join("keep"), b"foreign").unwrap();
    stage.clean(&evidence).unwrap();
    for preserved in [&scratch, &isolated, &candidate] {
        assert_eq!(std::fs::read(preserved.join("keep")).unwrap(), b"foreign");
    }
    cleanup(&config);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn plain_install_publishes_archive_across_filesystems() {
    let (mut config, request) = fixture();
    let parent = root(&config, &request).unwrap();
    let original = config.state_root.clone();
    let other = std::path::Path::new("/dev/shm").join(original.file_name().unwrap());
    if !std::path::Path::new("/dev/shm").is_dir()
        || std::fs::metadata("/dev/shm").unwrap().dev() == std::fs::metadata(&parent).unwrap().dev()
    {
        cleanup(&config);
        return;
    }
    let archive = std::fs::read(
        original
            .join("warm-skills")
            .join(&request.skill.archive_sha256),
    )
    .unwrap();
    std::fs::create_dir(&other).unwrap();
    config.state_root = other;
    crate::skills::cache_archive(
        &config,
        &cma_runtime_wire::agent::SkillArchive {
            sha256: request.skill.archive_sha256.clone(),
            bytes: archive,
        },
    )
    .unwrap();
    let receipt = install(&config, &reqwest::Client::new(), &request)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(parent.join(&request.skill.id).join("SKILL.md")).unwrap(),
        b"# Added skill\n"
    );
    assert_eq!(recover(&config, &request).unwrap(), Some(receipt));
    std::fs::remove_dir_all(original).unwrap();
    cleanup(&config);
}

#[tokio::test]
async fn skill_stage_recovers_each_interrupted_reservation() {
    let (config, request) = fixture();
    let parent = root(&config, &request).unwrap();
    let evidence = Stage::evidence(&config, &request);
    let allocation = evidence.with_extension("allocate");
    let prefix = format!(".cma-skill-{}", request.request_sha256);
    let foreign = parent.join(&prefix);
    std::fs::create_dir(&foreign).unwrap();
    std::fs::write(foreign.join("keep"), b"unrelated").unwrap();
    let staging = config.home.join(".cma/skill-staging");
    std::fs::create_dir(&staging).unwrap();
    let pending = staging.join(evidence.file_stem().unwrap());
    let metadata = std::fs::metadata(&staging).unwrap();
    let intent = format!("{}:{}", metadata.dev(), metadata.ino());
    for attempt in 0..40 {
        std::fs::write(&allocation, &intent).unwrap();
        if attempt % 3 != 0 {
            std::fs::create_dir(&pending).unwrap();
        }
        if attempt % 3 == 2 {
            let metadata = std::fs::metadata(&pending).unwrap();
            std::fs::write(
                &evidence,
                serde_json::to_vec(&serde_json::json!({
                    "attempt": 1, "device": metadata.dev(), "inode": metadata.ino(),
                }))
                .unwrap(),
            )
            .unwrap();
            Stage::read(&config, &evidence, &parent, &prefix)
                .unwrap()
                .unwrap()
                .clean(&evidence)
                .unwrap();
        }
        let stage = Stage::reserve(&config, &evidence, &parent, &prefix).unwrap();
        assert_eq!(stage.path, parent.join(format!("{prefix}-1")));
        stage.clean(&evidence).unwrap();
        assert!(std::fs::read_dir(&staging).unwrap().next().is_none());
    }
    for partial in [b"".as_slice(), br#"{"attempt":1,"dev"#] {
        std::fs::write(&evidence, partial).unwrap();
        assert!(Stage::read(&config, &evidence, &parent, &prefix)
            .unwrap()
            .is_none());
        assert!(!evidence.exists());
    }
    let receipt = install(&config, &reqwest::Client::new(), &request)
        .await
        .unwrap();
    assert!(receipt.matches(&request));
    assert_eq!(std::fs::read(foreign.join("keep")).unwrap(), b"unrelated");
    cleanup(&config);
}

#[tokio::test]
async fn live_skill_publishes_additively_and_recovers_lost_confirmation() {
    let (config, request) = fixture();
    preflight(&config, &request).unwrap();
    let operation = crate::mutation_journal::Operation::install_agent_skill(&request);
    let crate::mutation_journal::Begin::New(_ticket) =
        crate::mutation_journal::begin::<AgentSkillInstallReceipt>(&config, &operation).unwrap()
    else {
        panic!("new intent")
    };
    let receipt = install(&config, &reqwest::Client::new(), &request)
        .await
        .unwrap();
    // Crash after rename, before journal completion: recover the exact marker.
    let crate::mutation_journal::Begin::Started(ticket) =
        crate::mutation_journal::begin::<AgentSkillInstallReceipt>(&config, &operation).unwrap()
    else {
        panic!("durable intent")
    };
    assert_eq!(recover(&config, &request).unwrap(), Some(receipt.clone()));
    ticket.complete(&receipt).unwrap();
    assert_eq!(
        install(&config, &reqwest::Client::new(), &request)
            .await
            .unwrap(),
        receipt
    );
    let home = config.agent_home(request.agent_id.as_str());
    assert_eq!(
        std::fs::read_to_string(home.join("skills/research/SKILL.md")).unwrap(),
        "# Added skill\n"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("skills/existing/SKILL.md")).unwrap(),
        "existing content"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("AGENTS.md")).unwrap(),
        "preserve instructions"
    );
    let mut altered = request.clone();
    altered.skill.archive_sha256 = "b".repeat(64);
    altered.request_sha256 = altered.computed_sha256();
    assert!(recover(&config, &altered).is_err());
    cleanup(&config);
}

#[tokio::test]
async fn live_skill_refuses_existing_entries_and_symlinked_parents() {
    let (config, request) = fixture();
    let home = config.agent_home(request.agent_id.as_str());
    let target = home.join("skills/research");
    std::fs::create_dir(&target).unwrap();
    assert!(preflight(&config, &request).is_err());
    assert!(install(&config, &reqwest::Client::new(), &request)
        .await
        .is_err());
    let staging = home.join("skills/staged");
    std::fs::create_dir(&staging).unwrap();
    assert!(rename_new(&staging, &target).is_err());
    assert!(staging.exists());
    std::fs::rename(home.join("skills"), home.join("saved-skills")).unwrap();
    std::os::unix::fs::symlink(home.join("saved-skills"), home.join("skills")).unwrap();
    assert!(preflight(&config, &request).is_err());
    cleanup(&config);
}

#[tokio::test]
async fn live_skill_checksum_failure_leaves_other_files_untouched() {
    let (config, request) = fixture();
    std::fs::write(
        config
            .state_root
            .join("warm-skills")
            .join(&request.skill.archive_sha256),
        b"tampered",
    )
    .unwrap();
    let error = install(&config, &reqwest::Client::new(), &request)
        .await
        .unwrap_err();
    assert_eq!(error.code, "skill_checksum_mismatch");
    let home = config.agent_home(request.agent_id.as_str());
    assert!(!home.join("skills/research").exists());
    assert_eq!(
        std::fs::read_to_string(home.join("AGENTS.md")).unwrap(),
        "preserve instructions"
    );
    cleanup(&config);
}

#[test]
fn live_skill_authority_is_separate_per_skill_and_home_cleanup_dominates_replay() {
    use crate::mutation_journal::Operation;
    let (config, request) = fixture();
    let home = Operation::create_agent_home(&cma_runtime_wire::agent::AgentHomePlan {
        operation_id: "agent:agent-one:home:create:v1".into(),
        request_sha256: "a".repeat(64),
        agent_id: request.agent_id.clone(),
        files: Vec::new(),
        symlinks: Vec::new(),
        skills: Vec::new(),
    });
    crate::mutation_authority::admit(&config, 1, &home).unwrap();
    let first = Operation::install_agent_skill(&request);
    crate::mutation_authority::admit(&config, 2, &first).unwrap();
    let mut other = request.skill.clone();
    other.id = "review".into();
    let second = Operation::install_agent_skill(&AgentSkillInstallRequest::new(
        request.agent_id.clone(),
        other,
    ));
    crate::mutation_authority::admit(&config, 3, &second).unwrap();
    crate::mutation_authority::admit(&config, 4, &first).unwrap();
    let remove =
        Operation::remove_agent_home(&cma_runtime_wire::agent::AgentHomeRemoveRequest::new(
            "agent:agent-one:home:remove:v1",
            request.agent_id.clone(),
        ));
    crate::mutation_authority::admit(&config, 5, &remove).unwrap();
    assert!(crate::mutation_authority::admit(&config, 6, &first).is_err());
    assert_eq!(
        crate::mutation_authority::recovery_fence(&config, &first).unwrap(),
        None
    );
    cleanup(&config);
}
