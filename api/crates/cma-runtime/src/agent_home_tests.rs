use super::*;
use cma_runtime_wire::agent::{AgentSlot, HomeFile, HomeSymlink};

pub(crate) async fn materialize(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    plan: &AgentHomePlan,
) -> Result<PathBuf> {
    let staged = stage_home(config, client, plan).await?;
    staged.publish()
}

async fn stage_home(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    plan: &AgentHomePlan,
) -> Result<StagedHome> {
    let (stage, _) = create_home_stage(config, plan, false)?;
    let mut cleanup = Cleanup::new(stage.staging.clone());
    populate_home_stage(config, client, plan, &stage).await?;
    cleanup.disarm();
    Ok(stage)
}

fn recover_materialization(
    config: &RuntimeConfig,
    agent_id: &str,
    operation_id: &str,
) -> Result<Option<PathBuf>> {
    safe_component(agent_id, "agent id")?;
    let target = config.agent_home(agent_id);
    let parent = target.parent().expect("an agent home has a parent");
    if !existing_parents_are_directories(&config.home, parent)? {
        return Ok(None);
    }
    let staging = staging_path(config, agent_id, operation_id);
    let target_exists = real_directory_or_absent(&target, "agent home")?;
    let staging_exists = real_directory_or_absent(&staging, "agent home staging path")?;
    match (target_exists, staging_exists) {
        (true, false) => Ok(Some(target)),
        (false, true) => {
            crate::fs_durability::remove_dir_all(&staging)
                .map_err(home_io("remove incomplete staged agent home"))?;
            Ok(None)
        }
        (false, false) => Ok(None),
        (true, true) => Err(RuntimeError::rejected(
            "agent_home_create_indeterminate",
            "agent home has both staged and published directories",
        )),
    }
}

pub(crate) fn remove(config: &RuntimeConfig, agent_id: &str) -> Result<bool> {
    safe_component(agent_id, "agent id")?;
    let home = config.agent_home(agent_id);
    let parent = home.parent().expect("an agent home has a parent");
    if !existing_parents_are_directories(&config.home, parent)? {
        return Ok(false);
    }
    match std::fs::symlink_metadata(&home) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        Ok(_) => {
            return Err(RuntimeError::rejected(
                "agent_home_invalid",
                "agent home is not a directory",
            ))
        }
        Err(error) => return Err(home_io("inspect agent home")(error)),
    }
    crate::fs_durability::remove_dir_all(&home).map_err(home_io("remove agent home"))?;
    if let Some(parent) = home.parent() {
        let _ = crate::fs_durability::remove_dir(parent);
    }
    Ok(true)
}

fn real_directory_or_absent(path: &Path, label: &str) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => Ok(true),
        Ok(_) => Err(RuntimeError::rejected(
            "agent_home_invalid",
            format!("{label} is not a real directory"),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(home_io("inspect agent home recovery path")(error)),
    }
}

struct Cleanup(Option<PathBuf>);
impl Cleanup {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }
    fn disarm(&mut self) {
        self.0 = None;
    }
}
impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = crate::fs_durability::remove_dir_all(&path);
        }
    }
}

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
    let request = cma_runtime_wire::agent_filesystem::AgentFileWriteRequest {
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

#[test]
fn observed_parent_types_and_component_prefix_keep_distinct_outcomes() {
    let config = config("parent-observations");
    let root = config.home.join("agent");
    std::fs::create_dir(&root).unwrap();
    let sibling = config.home.join("agents");
    std::fs::create_dir(&sibling).unwrap();

    assert!(existing_parents_are_directories(&root, &root).unwrap());
    assert!(!existing_parents_are_directories(&root, &root.join("absent")).unwrap());
    assert_eq!(
        existing_parents_are_directories(&root, &sibling).unwrap_err().code,
        "agent_home_invalid"
    );
    let link = root.join("link");
    std::os::unix::fs::symlink(&sibling, &link).unwrap();
    assert_eq!(
        existing_parents_are_directories(&root, &link).unwrap_err().code,
        "agent_home_invalid"
    );
    assert_eq!(ensure_parents(&root, &link).unwrap_err().code, "agent_home_path_conflict");
    assert!(!sibling.join("child").exists());
    ensure_parents(&root, &root.join("ordinary/./child")).unwrap();
    assert!(root.join("ordinary/child").is_dir());
    std::fs::remove_dir_all(config.home).unwrap();
}
