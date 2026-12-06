use std::collections::BTreeMap;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use layer3_adapter::{AgentHomePlan, HomeFile, HomeSymlink};
use sha2::{Digest, Sha256};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::paths::{lexical_target, safe_component, safe_relative};

const MAX_HOME_FILE_BYTES: usize = 16 * 1024 * 1024;
const MAX_HOME_BYTES: usize = 64 * 1024 * 1024;
const MAX_HOME_ENTRIES: usize = 8_192;
const MAX_SKILLS: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlannedKind {
    File,
    Symlink,
    Skill,
}

pub(crate) struct StagedHome {
    pub(crate) staging: PathBuf,
    pub(crate) target: PathBuf,
}

impl StagedHome {
    pub(crate) fn publish(self) -> Result<PathBuf> {
        let (directory, target) = self.publish_in_parent()?;
        directory
            .sync_all()
            .map_err(home_io("sync published agent home"))?;
        Ok(target)
    }

    pub(crate) fn publish_unsynced(self) -> Result<PathBuf> {
        self.publish_in_parent().map(|(_, target)| target)
    }

    fn publish_in_parent(self) -> Result<(std::fs::File, PathBuf)> {
        let parent = self.target.parent().expect("an agent home has a parent");
        let directory = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(parent)
            .map_err(home_io("open agent home parent"))?;
        let staging_name = self
            .staging
            .file_name()
            .and_then(|name| name.to_str())
            .expect("agent home stage name is generated from a digest");
        if let Err(error) =
            crate::agent_attachment::publish_directory(&directory, staging_name, "home")
        {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                return Err(RuntimeError::rejected(
                    "agent_home_exists",
                    "agent home already exists",
                ));
            }
            return Err(home_io("publish agent home")(error));
        }
        Ok((directory, self.target))
    }
}

pub(crate) fn create_home_stage(
    config: &RuntimeConfig,
    plan: &AgentHomePlan,
    adopting: bool,
) -> Result<(StagedHome, u32)> {
    let mut dirty = std::collections::BTreeSet::new();
    let created = create_home_stage_deferred(config, plan, adopting, &mut dirty)?;
    crate::fs_durability::sync_dir_set(dirty).map_err(home_io("sync agent home stage"))?;
    Ok(created)
}

pub(crate) fn create_home_stage_deferred(
    config: &RuntimeConfig,
    plan: &AgentHomePlan,
    adopting: bool,
    dirty_parents: &mut std::collections::BTreeSet<PathBuf>,
) -> Result<(StagedHome, u32)> {
    safe_component(plan.agent_id.as_str(), "agent id")?;
    validate_plan(plan)?;
    let target = config.agent_home(plan.agent_id.as_str());
    let agent_root = target.parent().expect("an agent home has a parent");
    ensure_parents_deferred(&config.home, agent_root, dirty_parents)?;
    if !adopting && entry_exists(&target, "inspect existing agent home")? {
        return Err(RuntimeError::rejected(
            "agent_home_exists",
            "agent home already exists",
        ));
    }
    for attempt in 0..=u32::MAX {
        let staging =
            adoption_stage_path(config, plan.agent_id.as_str(), &plan.operation_id, attempt);
        match std::fs::create_dir(&staging) {
            Ok(()) => {
                dirty_parents.insert(agent_root.to_path_buf());
                return Ok((StagedHome { staging, target }, attempt));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(home_io("create staged agent home")(error)),
        }
    }
    Err(RuntimeError::rejected(
        "agent_home_staging_conflict",
        "agent home staging path already exists",
    ))
}

pub(crate) async fn populate_home_stage(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    plan: &AgentHomePlan,
    stage: &StagedHome,
) -> Result<()> {
    let planned = validate_plan(plan)?;
    let (staging, target, sandbox) = (
        stage.staging.clone(),
        stage.target.clone(),
        config.home.clone(),
    );
    let (plan_files, plan_symlinks, verify_now) = (
        plan.files.clone(),
        plan.symlinks.clone(),
        plan.skills.is_empty(),
    );
    let planned = tokio::task::spawn_blocking(move || -> Result<BTreeMap<PathBuf, PlannedKind>> {
        crate::agent_home_template::seed(&staging, &planned)?;
        let mut dirty_dirs = std::collections::BTreeSet::new();
        let mut files = Vec::with_capacity(plan_files.len());
        for file in &plan_files {
            let (output, parent) = write_file(&staging, file, &mut dirty_dirs)?;
            files.push(output);
            dirty_dirs.insert(parent);
        }
        for link in &plan_symlinks {
            dirty_dirs.insert(write_symlink(
                &staging,
                &target,
                &sandbox,
                link,
                &mut dirty_dirs,
            )?);
        }
        let dirs: Vec<PathBuf> = dirty_dirs.into_iter().collect();
        crate::fs_durability::sync_files_and_dirs(&files, &dirs)
            .map_err(home_io("sync agent home stage"))?;
        if verify_now {
            verify_materialized(&staging, &planned)?;
        }
        Ok(planned)
    })
    .await
    .map_err(|error| RuntimeError::unavailable("agent_home_io_failed", error.to_string()))??;
    if !plan.skills.is_empty() {
        for skill in &plan.skills {
            let destination = stage.staging.join("skills").join(&skill.id);
            ensure_parents(&stage.staging, destination.parent().unwrap())?;
            crate::skills::install_prepared(config, client, skill, &destination).await?;
        }
        verify_materialized(&stage.staging, &planned)?;
    }
    Ok(())
}

fn validate_plan(plan: &AgentHomePlan) -> Result<BTreeMap<PathBuf, PlannedKind>> {
    let entries = plan
        .files
        .len()
        .checked_add(plan.symlinks.len())
        .and_then(|entries| entries.checked_add(plan.skills.len()))
        .ok_or_else(|| RuntimeError::rejected("agent_home_too_large", "agent home is too large"))?;
    if entries > MAX_HOME_ENTRIES || plan.skills.len() > MAX_SKILLS {
        return Err(RuntimeError::rejected(
            "agent_home_too_large",
            format!("agent home exceeds {MAX_HOME_ENTRIES} entries or {MAX_SKILLS} skills"),
        ));
    }
    let mut planned = BTreeMap::new();
    let total = plan.files.iter().try_fold(0_usize, |total, file| {
        if file.bytes.len() > MAX_HOME_FILE_BYTES {
            return Err(RuntimeError::rejected(
                "agent_home_too_large",
                format!("agent home file {} exceeds its size limit", file.path),
            ));
        }
        total.checked_add(file.bytes.len()).ok_or_else(|| {
            RuntimeError::rejected("agent_home_too_large", "agent home is too large")
        })
    })?;
    if total > MAX_HOME_BYTES {
        return Err(RuntimeError::rejected(
            "agent_home_too_large",
            "agent home files exceed their aggregate size limit",
        ));
    }
    for file in &plan.files {
        insert_plan(
            &mut planned,
            safe_relative(&file.path, "home file path")?,
            PlannedKind::File,
        )?;
    }
    for link in &plan.symlinks {
        insert_plan(
            &mut planned,
            safe_relative(&link.path, "home symlink path")?,
            PlannedKind::Symlink,
        )?;
        if link.target.is_empty() || link.target.contains('\0') {
            return Err(RuntimeError::rejected(
                "agent_home_invalid",
                "agent home symlink target is empty or contains NUL",
            ));
        }
    }
    let mut skill_ids = std::collections::BTreeSet::new();
    for skill in &plan.skills {
        safe_component(&skill.id, "skill id")?;
        if !skill_ids.insert(&skill.id) {
            return Err(RuntimeError::rejected(
                "duplicate_skill",
                format!("skill {} is listed more than once", skill.id),
            ));
        }
        insert_plan(
            &mut planned,
            PathBuf::from("skills").join(&skill.id),
            PlannedKind::Skill,
        )?;
    }
    for path in planned.keys() {
        if path
            .ancestors()
            .skip(1)
            .filter(|p| !p.as_os_str().is_empty())
            .any(|p| planned.contains_key(p))
        {
            return Err(RuntimeError::rejected(
                "agent_home_path_conflict",
                format!(
                    "agent home path {} is below another planned entry",
                    path.display()
                ),
            ));
        }
    }
    Ok(planned)
}

fn insert_plan(
    planned: &mut BTreeMap<PathBuf, PlannedKind>,
    path: PathBuf,
    kind: PlannedKind,
) -> Result<()> {
    if planned.insert(path.clone(), kind).is_some() {
        return Err(RuntimeError::rejected(
            "agent_home_path_conflict",
            format!(
                "agent home path {} is listed more than once",
                path.display()
            ),
        ));
    }
    Ok(())
}

fn write_file(
    root: &Path,
    file: &HomeFile,
    dirty_dirs: &mut std::collections::BTreeSet<PathBuf>,
) -> Result<(std::fs::File, PathBuf)> {
    let relative = safe_relative(&file.path, "home file path")?;
    let path = root.join(relative);
    let parent = path.parent().unwrap().to_path_buf();
    ensure_parents_deferred(root, &parent, dirty_dirs)?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(home_io("create agent home file"))?;
    output
        .write_all(&file.bytes)
        .map_err(home_io("write agent home file"))?;
    Ok((output, parent))
}

fn write_symlink(
    root: &Path,
    final_root: &Path,
    sandbox: &Path,
    link: &HomeSymlink,
    dirty_dirs: &mut std::collections::BTreeSet<PathBuf>,
) -> Result<PathBuf> {
    let relative = safe_relative(&link.path, "home symlink path")?;
    let staged_path = root.join(&relative);
    let final_path = final_root.join(&relative);
    let target = Path::new(&link.target);
    if lexical_target(sandbox, &final_path, target).is_none() {
        return Err(RuntimeError::rejected(
            "agent_home_symlink_escape",
            format!("agent home symlink {} escapes the sandbox home", link.path),
        ));
    }
    let parent = staged_path.parent().unwrap().to_path_buf();
    ensure_parents_deferred(root, &parent, dirty_dirs)?;
    std::os::unix::fs::symlink(target, &staged_path)
        .map_err(home_io("create agent home symlink"))?;
    Ok(parent)
}

pub(crate) fn ensure_parents(root: &Path, parent: &Path) -> Result<()> {
    let mut dirty = std::collections::BTreeSet::new();
    ensure_parents_deferred(root, parent, &mut dirty)?;
    crate::fs_durability::sync_dir_set(dirty).map_err(home_io("sync agent home directory"))
}

pub(crate) fn ensure_parents_deferred(
    root: &Path,
    parent: &Path,
    dirty_parents: &mut std::collections::BTreeSet<PathBuf>,
) -> Result<()> {
    if !crate::paths::path_is_directory(root) {
        return Err(RuntimeError::rejected(
            "agent_home_invalid",
            "sandbox home is not a real directory",
        ));
    }
    let relative = parent.strip_prefix(root).map_err(|_| {
        RuntimeError::rejected("agent_home_invalid", "agent home parent escaped its root")
    })?;
    let mut current = root.to_path_buf();
    for part in relative.components() {
        let dir_parent = current.clone();
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => {
                return Err(RuntimeError::rejected(
                    "agent_home_path_conflict",
                    "agent home parent is not a directory",
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&current).map_err(home_io("create agent home directory"))?;
                dirty_parents.insert(dir_parent);
            }
            Err(error) => return Err(home_io("inspect agent home directory")(error)),
        }
    }
    Ok(())
}

pub(crate) fn existing_parents_are_directories(root: &Path, parent: &Path) -> Result<bool> {
    if !crate::paths::path_is_directory(root) {
        return Err(RuntimeError::rejected(
            "agent_home_invalid",
            "sandbox home is not a real directory",
        ));
    }
    let relative = parent.strip_prefix(root).map_err(|_| {
        RuntimeError::rejected("agent_home_invalid", "agent home parent escaped its root")
    })?;
    let mut current = root.to_path_buf();
    for part in relative.components() {
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => {
                return Err(RuntimeError::rejected(
                    "agent_home_invalid",
                    "agent home parent is not a real directory",
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(home_io("inspect agent home parent")(error)),
        }
    }
    Ok(true)
}

fn verify_materialized(root: &Path, planned: &BTreeMap<PathBuf, PlannedKind>) -> Result<()> {
    for (relative, kind) in planned {
        let metadata = std::fs::symlink_metadata(root.join(relative))
            .map_err(home_io("verify agent home entry"))?;
        let valid = match kind {
            PlannedKind::File => metadata.is_file() && !metadata.file_type().is_symlink(),
            PlannedKind::Symlink => metadata.file_type().is_symlink(),
            PlannedKind::Skill => metadata.is_dir() && !metadata.file_type().is_symlink(),
        };
        if !valid {
            return Err(RuntimeError::rejected(
                "agent_home_invalid",
                format!("agent home entry {} has the wrong type", relative.display()),
            ));
        }
    }
    Ok(())
}

pub(crate) fn staging_path(config: &RuntimeConfig, agent_id: &str, operation_id: &str) -> PathBuf {
    let digest = Sha256::digest(operation_id.as_bytes());
    config
        .agent_home(agent_id)
        .parent()
        .expect("an agent home has a parent")
        .join(format!(".home-staging-{digest:x}"))
}

pub(crate) fn adoption_stage_path(
    config: &RuntimeConfig,
    agent_id: &str,
    operation_id: &str,
    attempt: u32,
) -> PathBuf {
    let base = staging_path(config, agent_id, operation_id);
    if attempt == 0 {
        base
    } else {
        base.with_extension(attempt.to_string())
    }
}

fn entry_exists(path: &Path, operation: &'static str) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(home_io(operation)(error)),
    }
}

fn home_io(operation: &'static str) -> impl FnOnce(std::io::Error) -> RuntimeError + Copy {
    move |error| RuntimeError::unavailable("agent_home_io_failed", format!("{operation}: {error}"))
}

#[cfg(test)]
pub(crate) use tests::{materialize, remove};

#[cfg(test)]
#[path = "agent_home_tests.rs"]
mod tests;
