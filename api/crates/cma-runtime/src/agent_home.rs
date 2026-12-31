use std::collections::BTreeMap;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use cma_runtime::filesystem_rules::{
    agent_file_entry_kind, agent_home_collision, agent_home_entry_kind, agent_home_file_bytes,
    agent_home_link_text, agent_home_parent, agent_home_plan_count, agent_home_plan_slot,
    agent_home_presence, agent_home_probe_target, agent_home_stage_suffix, agent_home_total_bytes,
    agent_home_verify_in_stage,
    path_components_equal, AgentFileEntryKind, HomeFileBytes, HomeIoKind, HomeParent, HomePlanCount,
    HomePlannedKind as PlannedKind,
};
use cma_runtime_wire::agent::{AgentHomePlan, HomeFile, HomeSymlink};
use sha2::{Digest, Sha256};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::paths::{lexical_target, path_parts, safe_component, safe_relative};

const MAX_HOME_FILE_BYTES: usize = 16 * 1024 * 1024;
const MAX_HOME_BYTES: usize = 64 * 1024 * 1024;
const MAX_HOME_ENTRIES: usize = 8_192;
const MAX_SKILLS: usize = 128;

pub(crate) struct StagedHome {
    pub(crate) staging: PathBuf,
    pub(crate) target: PathBuf,
}

impl StagedHome {
    // formal: core — Publish the held stage with the checked collision rule and sync its parent. | filesystem_rules::agent_home_collision
    pub(crate) fn publish(self) -> Result<PathBuf> {
        let (directory, target) = self.publish_in_parent()?;
        directory
            .sync_all()
            .map_err(home_io("sync published agent home"))?;
        Ok(target)
    }

    // formal: core — Publish the held stage with the checked collision rule and return its target. | filesystem_rules::agent_home_collision
    pub(crate) fn publish_unsynced(self) -> Result<PathBuf> {
        self.publish_in_parent().map(|(_, target)| target)
    }

    // formal: core — Map the observed no-replace publication result through the checked collision rule. | filesystem_rules::agent_home_collision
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
            if agent_home_collision(home_io_kind(&error)) {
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

// formal: core — Stage the checked plan and sync its recorded parent directories. | filesystem_rules::agent_home_probe_target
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

// formal: core — Check the plan and parents, probe the target for a new Home, and retry only observed stage collisions. | filesystem_rules::agent_home_probe_target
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
    if agent_home_probe_target(adopting) && entry_exists(&target, "inspect existing agent home")? {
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
            Err(error) if agent_home_collision(home_io_kind(&error)) => {}
            Err(error) => return Err(home_io("create staged agent home")(error)),
        }
    }
    Err(RuntimeError::rejected(
        "agent_home_staging_conflict",
        "agent home staging path already exists",
    ))
}

// formal: core — Apply the checked verification timing before or after the original ordered skill installations. | filesystem_rules::agent_home_verify_in_stage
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
        agent_home_verify_in_stage(plan.skills.len()),
    );
    let planned = tokio::task::spawn_blocking(move || -> Result<BTreeMap<PathBuf, PlannedKind>> {
        crate::agent_home_template::seed(&sandbox, &staging, &planned)?;
        let mut dirty_dirs = std::collections::BTreeSet::new();
        let mut files = Vec::with_capacity(plan_files.len());
        for file in &plan_files {
            let (output, parent) = write_file(&staging, file, &mut dirty_dirs)?;
            files.push(output);
            dirty_dirs.insert(parent);
        }
        for link in &plan_symlinks {
            let dir = write_symlink(&staging, &target, &sandbox, link, &mut dirty_dirs)?;
            dirty_dirs.insert(dir);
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
    if !verify_now {
        for skill in &plan.skills {
            let destination = stage.staging.join("skills").join(&skill.id);
            ensure_parents(&stage.staging, destination.parent().unwrap())?;
            crate::skills::install_prepared(config, client, skill, &destination).await?;
        }
        verify_materialized(&stage.staging, &planned)?;
    }
    Ok(())
}

// formal: core — Apply checked count, byte, link text and occupancy rules in the original refusal order. | filesystem_rules::agent_home_plan_count
fn validate_plan(plan: &AgentHomePlan) -> Result<BTreeMap<PathBuf, PlannedKind>> {
    match agent_home_plan_count(
        plan.files.len(), plan.symlinks.len(), plan.skills.len(), MAX_HOME_ENTRIES, MAX_SKILLS,
    ) {
        HomePlanCount::Allowed => {}
        HomePlanCount::Overflow => {
            return Err(RuntimeError::rejected("agent_home_too_large", "agent home is too large"));
        }
        HomePlanCount::Limit => {
            return Err(RuntimeError::rejected(
                "agent_home_too_large",
                format!("agent home exceeds {MAX_HOME_ENTRIES} entries or {MAX_SKILLS} skills"),
            ));
        }
    }
    let mut planned = BTreeMap::new();
    let total = plan.files.iter().try_fold(0_usize, |total, file| {
        match agent_home_file_bytes(total, file.bytes.len(), MAX_HOME_FILE_BYTES) {
            HomeFileBytes::Total(next) => Ok(next),
            HomeFileBytes::Oversize => Err(RuntimeError::rejected(
                "agent_home_too_large",
                format!("agent home file {} exceeds its size limit", file.path),
            )),
            HomeFileBytes::Overflow => {
                Err(RuntimeError::rejected("agent_home_too_large", "agent home is too large"))
            }
        }
    })?;
    if !agent_home_total_bytes(total, MAX_HOME_BYTES) {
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
        if !agent_home_link_text(link.target.as_bytes()) {
            return Err(RuntimeError::rejected(
                "agent_home_invalid",
                "agent home symlink target is empty or contains NUL",
            ));
        }
    }
    let mut skill_ids = std::collections::BTreeSet::new();
    for skill in &plan.skills {
        safe_component(&skill.id, "skill id")?;
        if !agent_home_plan_slot(skill_ids.replace(&skill.id)) {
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
            .any(|p| !agent_home_plan_slot(planned.get(p)))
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

// formal: core — Treat an existing native map slot as a plan conflict. | filesystem_rules::agent_home_plan_slot
fn insert_plan(
    planned: &mut BTreeMap<PathBuf, PlannedKind>,
    path: PathBuf,
    kind: PlannedKind,
) -> Result<()> {
    if !agent_home_plan_slot(planned.insert(path.clone(), kind)) {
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

// formal: core — Pass the checked relative path and observed parent to the exclusive create and write. | filesystem_rules::agent_home_parent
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

// formal: core — Authorize the original target relative to the final Home before staging the link. | filesystem_rules::agent_home_lexical_prefix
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

// formal: core — Apply the checked parent observations and sync the directories that changed. | filesystem_rules::agent_home_parent
pub(crate) fn ensure_parents(root: &Path, parent: &Path) -> Result<()> {
    let mut dirty = std::collections::BTreeSet::new();
    ensure_parents_deferred(root, parent, &mut dirty)?;
    crate::fs_durability::sync_dir_set(dirty).map_err(home_io("sync agent home directory"))
}

// formal: core — Create a parent only after the checked observation says it is missing. | filesystem_rules::agent_home_parent
pub(crate) fn ensure_parents_deferred(
    root: &Path,
    parent: &Path,
    dirty_parents: &mut std::collections::BTreeSet<PathBuf>,
) -> Result<()> {
    let relative = home_parent_relative(root, parent)?;
    let mut current = root.to_path_buf();
    for part in relative.components() {
        let dir_parent = current.clone();
        current.push(part);
        match observe_home_parent(&current) {
            HomeParent::Directory => {}
            HomeParent::WrongType => {
                return Err(RuntimeError::rejected(
                    "agent_home_path_conflict",
                    "agent home parent is not a directory",
                ))
            }
            HomeParent::Missing => {
                std::fs::create_dir(&current).map_err(home_io("create agent home directory"))?;
                dirty_parents.insert(dir_parent);
            }
            HomeParent::Unavailable(error) => return Err(home_io("inspect agent home directory")(error)),
        }
    }
    Ok(())
}

// formal: core — Distinguish a missing parent, wrong native type and failed observation. | filesystem_rules::agent_home_parent
pub(crate) fn existing_parents_are_directories(root: &Path, parent: &Path) -> Result<bool> {
    let relative = home_parent_relative(root, parent)?;
    let mut current = root.to_path_buf();
    for part in relative.components() {
        current.push(part);
        match observe_home_parent(&current) {
            HomeParent::Directory => {}
            HomeParent::WrongType => {
                return Err(RuntimeError::rejected(
                    "agent_home_invalid",
                    "agent home parent is not a real directory",
                ))
            }
            HomeParent::Missing => return Ok(false),
            HomeParent::Unavailable(error) => return Err(home_io("inspect agent home parent")(error)),
        }
    }
    Ok(true)
}

// formal: core — Compare the actual native type of each staged entry with the planned kind. | filesystem_rules::agent_home_entry_kind
fn verify_materialized(root: &Path, planned: &BTreeMap<PathBuf, PlannedKind>) -> Result<()> {
    for (relative, kind) in planned {
        let metadata = std::fs::symlink_metadata(root.join(relative))
            .map_err(home_io("verify agent home entry"))?;
        if !agent_home_entry_kind(*kind, home_entry_kind(&metadata)) {
            return Err(RuntimeError::rejected(
                "agent_home_invalid",
                format!("agent home entry {} has the wrong type", relative.display()),
            ));
        }
    }
    Ok(())
}

// formal: no decision — Format the operation's existing digest as the deterministic stage name.
pub(crate) fn staging_path(config: &RuntimeConfig, agent_id: &str, operation_id: &str) -> PathBuf {
    let digest = Sha256::digest(operation_id.as_bytes());
    config
        .agent_home(agent_id)
        .parent()
        .expect("an agent home has a parent")
        .join(format!(".home-staging-{digest:x}"))
}

// formal: core — Use the bare stage name or the checked original attempt suffix. | filesystem_rules::agent_home_stage_suffix
pub(crate) fn adoption_stage_path(
    config: &RuntimeConfig,
    agent_id: &str,
    operation_id: &str,
    attempt: u32,
) -> PathBuf {
    let base = staging_path(config, agent_id, operation_id);
    match agent_home_stage_suffix(attempt) {
        None => base,
        Some(attempt) => base.with_extension(attempt.to_string()),
    }
}

// formal: core — Retain successful stat and its exact missing or I/O refusal outcomes. | filesystem_rules::agent_home_presence
fn entry_exists(path: &Path, operation: &'static str) -> Result<bool> {
    let observed = std::fs::symlink_metadata(path)
        .map(|_| ())
        .map_err(|error| (home_io_kind(&error), error));
    agent_home_presence(observed).map_err(home_io(operation))
}

// formal: core — Compare the real root and candidate parent components before deriving the native suffix. | filesystem_rules::path_components_equal
fn home_parent_relative<'a>(root: &Path, parent: &'a Path) -> Result<&'a Path> {
    if !matches!(observe_home_parent(root), HomeParent::Directory) {
        return Err(RuntimeError::rejected(
            "agent_home_invalid",
            "sandbox home is not a real directory",
        ));
    }
    let root_parts = path_parts(root);
    let count = root_parts.len();
    if !path_components_equal(&path_parts(parent), 0, &root_parts, 0, count) {
        return Err(RuntimeError::rejected(
            "agent_home_invalid",
            "agent home parent escaped its root",
        ));
    }
    parent.strip_prefix(root).map_err(|_| {
        RuntimeError::rejected("agent_home_invalid", "agent home parent escaped its root")
    })
}

// formal: core — Classify the original no-follow metadata result and preserve its native error. | filesystem_rules::agent_home_parent
pub(super) fn observe_home_parent(path: &Path) -> HomeParent<std::io::Error> {
    let observed = std::fs::symlink_metadata(path)
        .map(|metadata| home_entry_kind(&metadata))
        .map_err(|error| (home_io_kind(&error), error));
    agent_home_parent(observed)
}

// formal: core — Classify the native Unix mode with its original filesystem constants. | filesystem_rules::agent_file_entry_kind
#[allow(clippy::unnecessary_cast)] // libc's mode constant width depends on the platform.
pub(super) fn home_entry_kind(metadata: &std::fs::Metadata) -> AgentFileEntryKind {
    agent_file_entry_kind(
        metadata.mode(), libc::S_IFMT as u32, libc::S_IFDIR as u32,
        libc::S_IFREG as u32, libc::S_IFLNK as u32,
    )
}

// formal: no decision — Project the library error kind for the checked Home rules.
pub(super) fn home_io_kind(error: &std::io::Error) -> HomeIoKind {
    match error.kind() {
        std::io::ErrorKind::NotFound => HomeIoKind::Missing,
        std::io::ErrorKind::AlreadyExists => HomeIoKind::Occupied,
        _ => HomeIoKind::Other,
    }
}

// formal: no decision — Format the supplied operation and native error in the fixed Runtime error.
fn home_io(operation: &'static str) -> impl FnOnce(std::io::Error) -> RuntimeError + Copy {
    move |error| RuntimeError::unavailable("agent_home_io_failed", format!("{operation}: {error}"))
}

#[cfg(test)]
pub(crate) use tests::{materialize, remove};

#[cfg(test)]
#[path = "agent_home_tests.rs"]
mod tests;
