//! Refuse ambiguous or unsafe restored paths before any reconciliation effect.
use cma_runtime::filesystem_rules::{
    agent_home_collision, agent_home_presence, descriptor_file_version_matches,
    workspace_removal_ambiguous, workspace_removal_artifact, workspace_removal_component,
    workspace_removal_directory, workspace_removal_identity, workspace_removal_inspection,
    workspace_removal_live, workspace_removal_parent, workspace_removal_trash_name,
    workspace_removal_location, workspace_removal_marker,
    workspace_removal_prefix, workspace_removal_record_source, workspace_removal_source,
    workspace_trash_mismatch, workspace_trash_record, workspace_trash_record_prefix,
    workspace_trash_release, workspace_trash_resume, workspace_trash_successor,
    HomeParent, WorkspaceLocation, WorkspaceTrashName, WorkspaceTrashPrefix,
};
use cma_runtime_wire::wire::v4::RemoveWorkspacePayload;
use cma_runtime_wire::workspace::WorkspaceRemoveRequest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::agent_home::{home_entry_kind, home_io_kind, observe_home_parent};
use crate::fs_durability;
use crate::workspace_removal_intent::{read_cleanup, save_cleanup};
use crate::workspace_source::staging::{ensure_directory, exists};
use crate::workspace_source::{discard_unconfirmed, trash, verified_discard_checkout};

use crate::failure::{Result, RuntimeError};
use crate::paths::{path_part, path_parts, safe_component};

pub(crate) use cma_runtime::filesystem_rules::Presence;

// formal: core — Match the original identity only at the observed published location. | filesystem_rules::workspace_removal_location
pub(crate) fn inspect_live(home: &Path, workspace_id: &str, name: &str) -> Result<Presence> {
    safe_component(workspace_id, "workspace id")?;
    safe_component(name, "workspace name")?;
    if !workspace_removal_parent(observe_home_parent(home)) {
        return Err(unsafe_path());
    }
    let path = home.join(name);
    let identity = directory_if_present(&path)?.then(|| workspace_identity(&path)).transpose()?;
    match workspace_removal_location(identity.as_deref().map(str::as_bytes), workspace_id.as_bytes(), 0) {
        WorkspaceLocation::Absent => Ok(Presence::Absent),
        WorkspaceLocation::Original => Ok(Presence::Original),
        WorkspaceLocation::Successor => Ok(Presence::Successor),
        WorkspaceLocation::Unexpected => Err(unsafe_path()),
    }
}

// formal: core — Reject competing locations before reading the next identity. | filesystem_rules::workspace_removal_ambiguous
pub(crate) fn inspect_location(
    home: &Path,
    workspace_id: &str,
    name: &str,
) -> Result<(Presence, Option<PathBuf>)> {
    safe_component(workspace_id, "workspace id")?;
    safe_component(name, "workspace name")?;
    if !workspace_removal_parent(observe_home_parent(home)) {
        return Err(unsafe_path());
    }
    let cma = home.join(".cma");
    directory_if_present(&cma)?;
    let preparing = cma.join("preparing");
    let removing = cma.join("removing");
    directory_if_present(&preparing)?;
    directory_if_present(&removing)?;
    let paths = [
        home.join(name),
        preparing.join(workspace_id),
        removing.join(workspace_id),
    ];
    let mut found = None;
    for (index, path) in paths.iter().enumerate() {
        if !directory_if_present(path)? {
            continue;
        }
        if workspace_removal_ambiguous(found.as_ref()) {
            return Err(RuntimeError::rejected(
                "workspace_incarnation_ambiguous",
                "multiple published, staged or quarantined Workspace directories exist",
            ));
        }
        let identity = workspace_identity(path)?;
        found = Some(match workspace_removal_location(Some(identity.as_bytes()), workspace_id.as_bytes(), index) {
            WorkspaceLocation::Original => (Presence::Original, Some(path.to_owned())),
            WorkspaceLocation::Successor => (Presence::Successor, None),
            WorkspaceLocation::Absent | WorkspaceLocation::Unexpected => return Err(unsafe_path()),
        });
    }
    Ok(found.unwrap_or((Presence::Absent, None)))
}

// formal: core — Read the checked no-follow marker with the original byte bound. | filesystem_rules::workspace_removal_marker
fn workspace_identity(path: &Path) -> Result<String> {
    for directory in [path.join(".git"), path.join(".git/info")] {
        if !workspace_removal_parent(observe_home_parent(&directory)) {
            return Err(unsafe_path());
        }
    }
    let marker = path.join(".git/info/cma-workspace-id");
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(marker)
        .map_err(|_| unsafe_path())?;
    let metadata = file.metadata().map_err(|_| unsafe_path())?;
    if !workspace_removal_marker(home_entry_kind(&metadata), metadata.len()) {
        return Err(unsafe_path());
    }
    let mut identity = String::new();
    file.take(65)
        .read_to_string(&mut identity)
        .map_err(|_| unsafe_path())?;
    safe_component(&identity, "Workspace identity marker")?;
    Ok(identity)
}

// formal: core — Classify each no-follow directory observation before admitting it. | filesystem_rules::agent_home_parent
fn directory_if_present(path: &Path) -> Result<bool> {
    match observe_home_parent(path) {
        HomeParent::Directory => Ok(true),
        HomeParent::Missing => Ok(false),
        HomeParent::WrongType | HomeParent::Unavailable(_) => Err(unsafe_path()),
    }
}

// formal: no decision — Construct the fixed unsafe path refusal.
fn unsafe_path() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_removal_path_unsafe",
        "Workspace removal requires exact real directories and a regular immutable identity marker",
    )
}

// formal: core — Create only an absent trash root and check the original directory identity. | filesystem_rules::agent_home_presence
pub(crate) fn trash_root(home: &Path) -> Result<PathBuf> {
    if !workspace_removal_directory(home_entry_kind(&fs::symlink_metadata(home).map_err(trash_io_error)?)) {
        return Err(trash_identity_error());
    }
    let root = home.join(".trash");
    let present = fs::symlink_metadata(&root)
        .map(|_| ())
        .map_err(|error| (home_io_kind(&error), error));
    if !agent_home_presence(present).map_err(trash_io_error)? {
        match fs_durability::create_dir(&root) {
            Ok(()) => {}
            Err(error) if agent_home_collision(home_io_kind(&error)) => {}
            Err(error) => return Err(trash_io_error(error)),
        }
    }
    checked_directory(home, Path::new(".trash"))?;
    Ok(root)
}

// formal: core — Require ordinary components and matching device and mount in order. | filesystem_rules::workspace_removal_identity
pub(crate) fn checked_directory(home: &Path, relative: &Path) -> Result<fs::Metadata> {
    let home_metadata = fs::symlink_metadata(home).map_err(trash_io_error)?;
    if !workspace_removal_directory(home_entry_kind(&home_metadata)) {
        return Err(trash_identity_error());
    }
    let mut actual = home_metadata;
    let mut path = home.to_path_buf();
    let device = actual.dev();
    let mount = fs_durability::mount_identity(home).map_err(trash_io_error)?;
    for part in relative.components() {
        if !workspace_removal_component(path_part(part)) {
            return Err(trash_identity_error());
        }
        path.push(part);
        actual = fs::symlink_metadata(&path).map_err(trash_io_error)?;
        if !workspace_removal_directory(home_entry_kind(&actual))
            || !workspace_removal_identity(device, actual.dev())
            || !workspace_removal_identity(mount, fs_durability::mount_identity(&path).map_err(trash_io_error)?)
        {
            return Err(trash_identity_error());
        }
    }
    Ok(actual)
}

// formal: core — Check each child device and mount before descending. | filesystem_rules::workspace_removal_identity
pub(crate) fn validate_tree(path: &Path, device: u64, mount: u64) -> Result<()> {
    let mut pending = vec![path.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).map_err(trash_io_error)? {
            let entry = entry.map_err(trash_io_error)?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(trash_io_error)?;
            if !workspace_removal_identity(device, metadata.dev())
                || !workspace_removal_identity(mount, fs_durability::mount_identity(&entry.path()).map_err(trash_io_error)?)
            {
                return Err(trash_identity_error());
            }
            if workspace_removal_directory(home_entry_kind(&metadata)) {
                pending.push(entry.path());
            }
        }
    }
    Ok(())
}

// formal: no decision — Construct the fixed identity refusal.
pub(crate) fn trash_identity_error() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_trash_identity_changed",
        "trash requires the exact owned directory on the home filesystem",
    )
}

// formal: no decision — Carry the native error with the fixed trash I/O code.
pub(crate) fn trash_io_error(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("workspace_trash_unavailable", error.to_string())
}

// formal: core — Use the checked namespace and original digest, device and inode. | filesystem_rules::workspace_removal_prefix
pub(crate) fn trash_destination(
    root: &Path,
    relative: &Path,
    (device, inode): (u64, u64),
    operation: &str,
    workspace_id: Option<&str>,
    held: bool,
) -> Result<PathBuf> {
    safe_component(operation, "trash operation ID")?;
    let digest = Sha256::digest(relative.as_os_str().as_encoded_bytes());
    let prefix = match workspace_removal_prefix(held, workspace_id) {
        WorkspaceTrashPrefix::Held => ".".to_owned(),
        WorkspaceTrashPrefix::Workspace(id) => format!("workspace-{:x}-", Sha256::digest(id.as_bytes())),
        WorkspaceTrashPrefix::Legacy => String::new(),
    };
    Ok(root.join(format!(
        "{prefix}{operation}-{digest:x}-{device:x}-{inode:x}"
    )))
}

// formal: core — Choose the original identity probe from the observed .git kind. | filesystem_rules::workspace_removal_artifact
pub(crate) fn artifact_workspace(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path.join(".git")) {
        Ok(metadata) => match workspace_removal_artifact(home_entry_kind(&metadata)) {
            Some(true) => workspace_identity(path).map(Some),
            Some(false) => Ok(None),
            None => Err(trash_identity_error()),
        },
        Err(error) => agent_home_presence::<_>(Err((home_io_kind(&error), error)))
            .map(|_| None)
            .map_err(trash_io_error),
    }
}

// formal: core — Select the original namespace before checking the operation and retained identity. | filesystem_rules::workspace_removal_trash_name
pub(crate) fn qualified_trash_operation<'a>(name: &'a str, path: &Path) -> Result<Option<&'a str>> {
    match workspace_removal_trash_name(name.as_bytes()) {
        WorkspaceTrashName::Workspace { digest_start, digest_end, operation_start } => {
            let expected = &name[digest_start..digest_end];
            let operation = &name[operation_start..];
            safe_component(operation, "trash operation ID")?;
            let workspace_id = workspace_identity(path)?;
            if descriptor_file_version_matches(format!("{:x}", Sha256::digest(workspace_id.as_bytes())).as_bytes(), expected.as_bytes()) {
                return Ok(Some(operation));
            }
            Err(trash_identity_error())
        }
        WorkspaceTrashName::Artifact { operation_start } => {
            let operation = &name[operation_start..];
            safe_component(operation, "trash operation ID")?;
            Ok(Some(operation))
        }
        WorkspaceTrashName::Legacy => {
            safe_component(name, "legacy trash operation ID")?;
            Ok(None)
        }
    }
}

// formal: core — Sync the original source parent and checked trash root in order. | filesystem_rules::agent_home_presence
pub(crate) fn sync_move_parents(home: &Path, source_parent: &Path) -> Result<()> {
    fs_durability::sync_directory(source_parent).map_err(trash_io_error)?;
    fs_durability::sync_directory(&trash_root(home)?).map_err(trash_io_error)
}

struct RemovalScope<'a> {
    operation: &'a str,
    workspace_id: &'a str,
    name: &'a str,
    historical: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemovalIsolation {
    #[serde(alias = "rt_op_id")]
    operation: String,
    workspace_id: String,
    name: String,
    #[serde(default)]
    source: Option<PathBuf>,
    identity: (u64, u64),
    isolated: bool,
}

// formal: core — Apply the current-format inspection and durable isolation to the original request. | filesystem_rules::workspace_removal_inspection
pub(crate) fn isolate_removed_workspace(
    home: &Path,
    request: &RemoveWorkspacePayload,
) -> Result<()> {
    RemovalScope {
        operation: &request.rt_op_id,
        workspace_id: &request.workspace_id,
        name: &request.name,
        historical: false,
    }
    .isolate(home)
}

// formal: core — Retain historical scope and preserve the checked mismatch refusal. | filesystem_rules::workspace_trash_mismatch
pub(crate) fn isolate_historical_workspace(
    home: &Path,
    request: &WorkspaceRemoveRequest,
) -> Result<()> {
    let operation = format!("{:x}", Sha256::digest(request.operation_id.as_bytes()));
    RemovalScope {
        operation: &operation,
        workspace_id: &request.workspace_id,
        name: &request.name,
        historical: true,
    }
    .isolate(home)
    .map_err(|error| {
        if workspace_trash_mismatch(error.code.as_bytes()) {
            error
        } else {
            discard_unconfirmed(error.detail)
        }
    })
}

impl RemovalScope<'_> {
    // formal: core — Retain the original recorded path or the current-format fallback. | filesystem_rules::workspace_removal_record_source
    fn recorded_source<'a>(&'a self, saved: &'a RemovalIsolation) -> Option<&'a Path> {
        workspace_removal_record_source(self.historical, saved.source.as_deref(), Path::new(self.name))
    }

    // formal: core — Apply the checked identity rule to the published or historical location. | filesystem_rules::workspace_removal_inspection
    fn inspect(&self, home: &Path) -> Result<(Presence, Option<PathBuf>)> {
        if workspace_removal_inspection(self.historical) {
            return inspect_location(home, self.workspace_id, self.name);
        }
        let presence = inspect_live(home, self.workspace_id, self.name)?;
        Ok((
            presence,
            workspace_removal_live(presence, self.name).map(|name| home.join(name)),
        ))
    }

    // formal: core — Compare exact native paths with the published or admitted historical locations. | filesystem_rules::workspace_removal_source
    fn permits_source(&self, source: &Path) -> bool {
        let preparing = Path::new(".cma/preparing").join(self.workspace_id);
        let removing = Path::new(".cma/removing").join(self.workspace_id);
        workspace_removal_source(
            self.historical, &path_parts(source), &path_parts(Path::new(self.name)),
            &path_parts(&preparing), &path_parts(&removing),
        )
    }

    // formal: core — Bind the record and confirm isolation before releasing the original directory. | filesystem_rules::workspace_trash_record
    fn isolate(&self, home: &Path) -> Result<()> {
        let (presence, original) = self.inspect(home)?;
        let control = home.join(".cma");
        let records = control.join("workspace-removals");
        let prefix = workspace_trash_record_prefix(self.historical);
        let marker = records.join(format!("{prefix}{}.json", self.operation));
        if original.is_some() || exists(&control)? {
            ensure_directory(home, &control)?;
        }
        let saved = if original.is_some() || exists(&records)? {
            ensure_directory(home, &records)?;
            read_cleanup::<RemovalIsolation>(&marker)?
        } else {
            None
        };
        let mut saved = match saved {
            Some(saved)
                if workspace_trash_record(
                    self.operation.as_bytes(), self.workspace_id.as_bytes(), self.name.as_bytes(),
                    saved.operation.as_bytes(), saved.workspace_id.as_bytes(), saved.name.as_bytes(),
                )
                    && self
                        .recorded_source(&saved)
                        .is_some_and(|source| self.permits_source(source)) =>
            {
                saved
            }
            Some(_) => {
                return Err(discard_unconfirmed(
                    "removal isolation belongs to another workspace",
                ))
            }
            None => {
                let Some(source) = original else {
                    if workspace_trash_successor(self.historical, presence) {
                        return Err(RuntimeError::rejected(
                            "workspace_incarnation_mismatch",
                            "workspace path belongs to a successor",
                        ));
                    }
                    return sync_move_parents(home, home);
                };
                let target = verified_discard_checkout(home, &source, self.workspace_id, None)?;
                let saved = RemovalIsolation {
                    operation: self.operation.into(),
                    workspace_id: self.workspace_id.into(),
                    name: self.name.into(),
                    source: Some(
                        source
                            .strip_prefix(home)
                            .map_err(|_| trash_identity_error())?
                            .to_owned(),
                    ),
                    identity: target.identity(),
                    isolated: false,
                };
                save_cleanup(&marker, &saved)?;
                saved
            }
        };
        let source = home.join(
            self.recorded_source(&saved)
                .ok_or_else(trash_identity_error)?,
        );
        let target = trash::OwnedPath::expected(home, &source, saved.identity)?;
        if workspace_trash_resume(saved.isolated) {
            if !trash::has_legacy_trash_entry(home, &target, self.operation, self.workspace_id)? {
                trash::hold_in_trash(home, &target, self.operation, self.workspace_id)?;
            }
            saved.isolated = true;
            save_cleanup(&marker, &saved)?;
        }
        if !workspace_trash_release(self.inspect(home)?.0) {
            return Err(discard_unconfirmed("workspace reappeared during removal"));
        }
        trash::release_held_trash(home, &target, self.operation, self.workspace_id)?;
        fs_durability::remove_file(&marker).map_err(trash_io_error)
    }
}

#[cfg(test)]
pub(crate) fn isolate_fixture(
    home: &Path,
    path: &Path,
    target: &trash::OwnedPath,
    operation: &str,
) -> PathBuf {
    fs::create_dir_all(path.join(".git/info")).unwrap();
    fs::write(path.join(".git/info/cma-workspace-id"), "original").unwrap();
    trash::hold_in_trash(home, target, operation, "original").unwrap();
    trash::release_held_trash(home, target, operation, "original").unwrap();
    trash_destination(
        &home.join(".trash"),
        path.strip_prefix(home).unwrap(),
        target.identity(),
        operation,
        Some("original"),
        false,
    )
    .unwrap()
}

#[cfg(test)]
#[test]
fn workspace_removal_namespace_requires_the_original_marker_only_for_workspace_names() {
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let digest = format!("{:x}", Sha256::digest(b"original"));
    let name = format!("workspace-{digest}-op-with-hyphens");
    assert_eq!(qualified_trash_operation("legacy", &path).unwrap(), None);
    assert_eq!(qualified_trash_operation("~artifact-op", &path).unwrap(), Some("op"));
    assert_eq!(qualified_trash_operation("workspace-short-op", &path).unwrap(), None);
    assert!(qualified_trash_operation("~artifact-", &path).is_err());
    assert!(qualified_trash_operation(&name, &path).is_err());
    fs::create_dir_all(path.join(".git/info")).unwrap();
    let marker = path.join(".git/info/cma-workspace-id");
    fs::write(&marker, "original").unwrap();
    assert_eq!(qualified_trash_operation(&name, &path).unwrap(), Some("op-with-hyphens"));
    assert!(qualified_trash_operation(&format!("workspace-{digest}-"), &path).is_err());
    fs::write(&marker, "successor").unwrap();
    assert_eq!(qualified_trash_operation(&name, &path).unwrap_err().code, "workspace_trash_identity_changed");
    fs::remove_dir_all(path).unwrap();
}

#[cfg(test)]
#[test]
fn workspace_removal_inspection_scope_and_symlink_guards() {
    let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let staged = home.join(".cma/preparing/original");
    let marker = ".git/info/cma-workspace-id";
    fs::create_dir_all(staged.join(".git/info")).unwrap();
    fs::write(staged.join(marker), "original").unwrap();
    let current = RemovalScope {
        operation: "op", workspace_id: "original", name: "notes", historical: false,
    };
    let history = RemovalScope { historical: true, ..current };
    assert_eq!(current.inspect(&home).unwrap(), (Presence::Absent, None));
    assert_eq!(history.inspect(&home).unwrap(), (Presence::Original, Some(staged.clone())));
    let published = home.join("notes");
    fs::rename(&staged, &published).unwrap();
    assert_eq!(current.inspect(&home).unwrap(), (Presence::Original, Some(published.clone())));
    fs::write(published.join(marker), "successor").unwrap();
    assert_eq!(current.inspect(&home).unwrap(), (Presence::Successor, None));
    let link = home.join("link");
    std::os::unix::fs::symlink(&published, &link).unwrap();
    assert!(inspect_live(&link, "original", "notes").is_err());
    assert!(inspect_location(&link, "original", "notes").is_err());
    assert!(trash_root(&link).is_err());
    assert!(checked_directory(&home, Path::new("link")).is_err());
    fs::remove_dir_all(published.join(".git/info")).unwrap();
    std::os::unix::fs::symlink(&home, published.join(".git/info")).unwrap();
    assert!(workspace_identity(&published).is_err());
    fs::remove_dir_all(home).unwrap();
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn workspace_historical_restart_requires_the_recorded_isolation() {
    for relative in ["notes", ".cma/preparing/original", ".cma/removing/original"] {
        for scenario in ["held", "successor", "new-id", "new-inode"] {
            let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            let source = home.join(relative);
            let lineage = ".git/info/cma-workspace-id";
            fs::create_dir_all(source.join(".git/info")).unwrap();
            fs::write(source.join(lineage), "original").unwrap();
            let original = source.metadata().unwrap().ino();
            let request = WorkspaceRemoveRequest::new("historical:remove", "original", "notes");
            fs_durability::fail_rename_sync_for_test(&source, std::io::ErrorKind::Interrupted);
            assert!(
                crate::workspace_source::remove(&home, &request)
                    .unwrap_err()
                    .retryable
            );
            let held = fs::read_dir(home.join(".trash"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            assert_eq!(held.metadata().unwrap().ino(), original);
            assert!(!source.exists());
            if scenario == "successor" {
                fs::create_dir_all(home.join("notes/.git/info")).unwrap();
                fs::write(home.join("notes").join(lineage), "successor").unwrap();
            } else if scenario == "new-id" {
                fs::rename(&held, &source).unwrap();
                fs::write(source.join(lineage), "successor").unwrap();
            } else if scenario == "new-inode" {
                fs::rename(&held, home.join("saved-checkout")).unwrap();
                fs::create_dir_all(source.join(".git/info")).unwrap();
                fs::write(source.join(lineage), "original").unwrap();
            }
            let result = crate::workspace_source::remove(&home, &request);
            if matches!(scenario, "held" | "successor") {
                result.unwrap();
                assert!(!held.exists());
                if scenario == "successor" {
                    assert_eq!(
                        fs::read(home.join("notes").join(lineage)).unwrap(),
                        b"successor"
                    );
                }
            } else {
                assert!(result.unwrap_err().retryable);
                assert_eq!(
                    source.metadata().unwrap().ino() == original,
                    scenario == "new-id"
                );
            }
            fs::remove_dir_all(home).unwrap();
        }
    }
}
