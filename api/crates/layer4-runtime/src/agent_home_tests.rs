use layer3_adapter::{AgentSlot, HomeFile, HomeSymlink};

use super::*;

fn config(name: &str) -> RuntimeConfig {
    let root = std::env::temp_dir().join(format!("cma-agent-home-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    RuntimeConfig::for_test(root)
}

#[test]
fn equal_file_write_skips_abandoned_stage_and_preserves_mode_on_replay() {
    use base64::Engine as _;
    use std::os::unix::fs::PermissionsExt as _;

    if !crate::agent_filesystem::tests::legacy_mode_test_in_child(
        "agent_home::tests::equal_file_write_skips_abandoned_stage_and_preserves_mode_on_replay",
    ) {
        return;
    }
    let config = config("write-stage-recovery");
    let target = config.home.join("profile");
    std::fs::write(&target, b"old").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();
    let bytes = b"new profile";
    let new_digest = format!("{:x}", Sha256::digest(bytes));
    let previous = Some(format!("{:x}", Sha256::digest(b"old")));
    let boot = "a".repeat(32);
    let identity = serde_json::to_vec(&(&boot, "profile", &previous, &new_digest)).unwrap();
    let stale = config
        .home
        .join(format!(".cma-write-{:x}", Sha256::digest(identity)));
    std::fs::write(&stale, b"unclaimed partial").unwrap();
    let request = layer3_adapter::AgentFileWriteRequest {
        owner_access: true,
        protected_paths: Vec::new(),
        sandbox_id: config.sandbox_id.clone(),
        runtime_generation: config.generation,
        boot_id: boot,
        path: "profile".into(),
        expected_sha256: previous,
        content_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        directory: false,
    };
    let first = crate::agent_filesystem::write(&config, request.clone()).unwrap();
    let replay = crate::agent_filesystem::write(&config, request).unwrap();
    assert_eq!(first.sha256, new_digest);
    assert_eq!(replay, first);
    assert_eq!(std::fs::read(&target).unwrap(), bytes);
    assert_eq!(
        std::fs::metadata(target).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(std::fs::read(stale).unwrap(), b"unclaimed partial");
    std::fs::remove_dir_all(config.home).unwrap();
}

#[tokio::test]
async fn files_and_safe_links_publish_as_one_agent_home() {
    let config = config("materialize");
    std::fs::create_dir_all(config.home.join(".cma/provider/codex")).unwrap();
    std::fs::write(config.home.join(".cma/provider/codex/auth.json"), "{}").unwrap();
    let home = materialize(
        &config,
        &reqwest::Client::new(),
        &AgentHomePlan {
            operation_id: "agent:agent-1:home:create:v1".into(),
            request_sha256: "a".repeat(64),
            agent_id: AgentSlot::new("agent-1"),
            files: vec![HomeFile {
                path: "config.toml".into(),
                bytes: b"model = \"test\"\n".to_vec(),
            }],
            symlinks: vec![HomeSymlink {
                path: "auth.json".into(),
                target: config
                    .home
                    .join(".cma/provider/codex/auth.json")
                    .to_string_lossy()
                    .into_owned(),
            }],
            skills: Vec::new(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        "model = \"test\"\n"
    );
    assert!(std::fs::symlink_metadata(home.join("auth.json"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(remove(&config, "agent-1").unwrap());
    assert!(!home.exists());
    std::fs::remove_dir_all(config.home).unwrap();
}

#[tokio::test]
async fn traversal_and_symlink_parent_conflicts_leave_no_home() {
    let config = config("refuse");
    let plan = AgentHomePlan {
        operation_id: "agent:agent-1:home:create:v1".into(),
        request_sha256: "b".repeat(64),
        agent_id: AgentSlot::new("agent-1"),
        files: vec![HomeFile {
            path: "skills/link/owned".into(),
            bytes: vec![1],
        }],
        symlinks: vec![HomeSymlink {
            path: "skills/link".into(),
            target: "/tmp".into(),
        }],
        skills: Vec::new(),
    };
    assert!(materialize(&config, &reqwest::Client::new(), &plan)
        .await
        .is_err());
    assert!(!config.agent_home("agent-1").exists());
    std::fs::remove_dir_all(config.home).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_agent_root_cannot_redirect_materialization() {
    let config = config("symlink-root");
    let outside = config.home.with_extension("outside");
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, config.home.join(".cma")).unwrap();
    let error = materialize(
        &config,
        &reqwest::Client::new(),
        &AgentHomePlan {
            operation_id: "agent:agent-1:home:create:v1".into(),
            request_sha256: "c".repeat(64),
            agent_id: AgentSlot::new("agent-1"),
            files: vec![HomeFile {
                path: "config.toml".into(),
                bytes: b"protected".to_vec(),
            }],
            symlinks: Vec::new(),
            skills: Vec::new(),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "agent_home_path_conflict");
    assert!(!outside.join("agents/agent-1/home/config.toml").exists());
    std::fs::remove_file(config.home.join(".cma")).unwrap();
    std::fs::remove_dir_all(config.home).unwrap();
    std::fs::remove_dir_all(outside).unwrap();
}

#[tokio::test]
async fn recovery_accepts_an_atomically_published_home() {
    let config = config("recover-published");
    let plan = AgentHomePlan {
        operation_id: "agent:agent-1:home:create:v1".into(),
        request_sha256: "d".repeat(64),
        agent_id: AgentSlot::new("agent-1"),
        files: vec![HomeFile {
            path: "config.toml".into(),
            bytes: b"published".to_vec(),
        }],
        symlinks: Vec::new(),
        skills: Vec::new(),
    };
    let published = materialize(&config, &reqwest::Client::new(), &plan)
        .await
        .unwrap();

    assert_eq!(
        recover_materialization(&config, "agent-1", &plan.operation_id).unwrap(),
        Some(published)
    );
    std::fs::remove_dir_all(config.home).unwrap();
}

#[test]
fn recovery_removes_incomplete_deterministic_staging() {
    let config = config("recover-staging");
    let operation_id = "agent:agent-1:home:create:v1";
    let staging = staging_path(&config, "agent-1", operation_id);
    std::fs::create_dir_all(&staging).unwrap();
    std::fs::write(staging.join("partial"), b"incomplete").unwrap();

    assert_eq!(
        recover_materialization(&config, "agent-1", operation_id).unwrap(),
        None
    );
    assert!(!staging.exists());
    std::fs::remove_dir_all(config.home).unwrap();
}

#[test]
fn removal_recovers_when_the_home_is_already_absent() {
    let config = config("remove-absent");
    assert!(!remove(&config, "agent-1").unwrap());
    std::fs::remove_dir_all(config.home).unwrap();
}
