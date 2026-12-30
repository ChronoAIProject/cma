//! Refuse ambiguous or unsafe restored paths before any reconciliation effect.
use cma_runtime::discard::{
    checkout_site, isolation_key, isolation_source, marker_shape, trash_digest,
};
use cma_runtime_wire::wire::v4::RemoveWorkspacePayload;
use cma_runtime_wire::workspace::WorkspaceRemoveRequest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::fs_durability;
use crate::workspace_removal_intent::{read_cleanup, save_cleanup};
use crate::workspace_source::staging::{ensure_directory, exists};
use crate::workspace_source::{discard_unconfirmed, trash, verified_discard_checkout};

use crate::failure::{Result, RuntimeError};
use crate::paths::{path_is_directory, safe_component};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    Absent,
    Original,
    Successor,
}

pub(crate) fn inspect_live(home: &Path, workspace_id: &str, name: &str) -> Result<Presence> {
    safe_component(workspace_id, "workspace id")?;
    safe_component(name, "workspace name")?;
    if !path_is_directory(home) {
        return Err(unsafe_path());
    }
    let path = home.join(name);
    if !directory_if_present(&path)? {
        return Ok(Presence::Absent);
    }
    classify_checkout(&path, workspace_id, 0)
}

// formal: blocked — Read the checkout marker through a no-follow descriptor before mapping the observed ID. | checkout_site_contract
fn classify_checkout(path: &Path, workspace_id: &str, index: usize) -> Result<Presence> {
    let identity = workspace_identity(path)?;
    match checkout_site(index, identity.as_bytes(), workspace_id.as_bytes()) {
        Some(true) => Ok(Presence::Original),
        Some(false) => Ok(Presence::Successor),
        None => Err(unsafe_path()),
    }
}

// formal: blocked — Observe directory presence in order and stop on a second location before opening its marker. | checkout_site_contract
pub(crate) fn inspect_location(
    home: &Path,
    workspace_id: &str,
    name: &str,
) -> Result<(Presence, Option<PathBuf>)> {
    safe_component(workspace_id, "workspace id")?;
    safe_component(name, "workspace name")?;
    if !path_is_directory(home) {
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
        if found.is_some() {
            return Err(RuntimeError::rejected(
                "workspace_incarnation_ambiguous",
                "multiple published, staged or quarantined Workspace directories exist",
            ));
        }
        let presence = classify_checkout(path, workspace_id, index)?;
        let original = (presence == Presence::Original).then(|| path.to_owned());
        found = Some((presence, original));
    }
    Ok(found.unwrap_or((Presence::Absent, None)))
}

// formal: blocked — Inspect native descriptor metadata before reading and validating the marker text. | marker_shape_contract
fn workspace_identity(path: &Path) -> Result<String> {
    for directory in [path.join(".git"), path.join(".git/info")] {
        if !path_is_directory(&directory) {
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
    if !marker_shape(metadata.is_file(), metadata.len()) {
        return Err(unsafe_path());
    }
    let mut identity = String::new();
    file.take(65)
        .read_to_string(&mut identity)
        .map_err(|_| unsafe_path())?;
    safe_component(&identity, "Workspace identity marker")?;
    Ok(identity)
}

fn directory_if_present(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err(unsafe_path()),
    }
}

fn unsafe_path() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_removal_path_unsafe",
        "Workspace removal requires exact real directories and a regular immutable identity marker",
    )
}

pub(crate) fn trash_root(home: &Path) -> Result<PathBuf> {
    if !fs::symlink_metadata(home).map_err(trash_io_error)?.is_dir() {
        return Err(trash_identity_error());
    }
    let root = home.join(".trash");
    match fs::symlink_metadata(&root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match fs_durability::create_dir(&root) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(trash_io_error(error)),
            }
        }
        Err(error) => return Err(trash_io_error(error)),
        Ok(_) => {}
    }
    checked_directory(home, Path::new(".trash"))?;
    Ok(root)
}

pub(crate) fn checked_directory(home: &Path, relative: &Path) -> Result<fs::Metadata> {
    let home_metadata = fs::symlink_metadata(home).map_err(trash_io_error)?;
    if !home_metadata.is_dir() {
        return Err(trash_identity_error());
    }
    let mut actual = home_metadata;
    let mut path = home.to_path_buf();
    let device = actual.dev();
    let mount = fs_durability::mount_identity(home).map_err(trash_io_error)?;
    for part in relative.components() {
        if !matches!(part, std::path::Component::Normal(_)) {
            return Err(trash_identity_error());
        }
        path.push(part);
        actual = fs::symlink_metadata(&path).map_err(trash_io_error)?;
        if !actual.is_dir()
            || actual.dev() != device
            || fs_durability::mount_identity(&path).map_err(trash_io_error)? != mount
        {
            return Err(trash_identity_error());
        }
    }
    Ok(actual)
}

pub(crate) fn validate_tree(path: &Path, device: u64, mount: u64) -> Result<()> {
    let mut pending = vec![path.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).map_err(trash_io_error)? {
            let entry = entry.map_err(trash_io_error)?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(trash_io_error)?;
            if metadata.dev() != device
                || fs_durability::mount_identity(&entry.path()).map_err(trash_io_error)? != mount
            {
                return Err(trash_identity_error());
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Ok(())
}

pub(crate) fn trash_identity_error() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_trash_identity_changed",
        "trash requires the exact owned directory on the home filesystem",
    )
}

pub(crate) fn trash_io_error(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("workspace_trash_unavailable", error.to_string())
}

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
    let prefix = match (held, workspace_id) {
        (true, _) => ".".to_owned(),
        (false, Some(id)) => format!("workspace-{:x}-", Sha256::digest(id.as_bytes())),
        (false, None) => String::new(),
    };
    Ok(root.join(format!(
        "{prefix}{operation}-{digest:x}-{device:x}-{inode:x}"
    )))
}

pub(crate) fn artifact_workspace(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path.join(".git")) {
        Ok(metadata) if metadata.is_dir() => workspace_identity(path).map(Some),
        Ok(metadata) if metadata.is_file() => Ok(None),
        Ok(_) => Err(trash_identity_error()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(trash_io_error(error)),
    }
}

// formal: blocked — Read filesystem identity and compute the qualified SHA-256 text with sha2. | trash_digest_contract
pub(crate) fn qualified_trash_operation<'a>(name: &'a str, path: &Path) -> Result<Option<&'a str>> {
    if let Some((expected, operation)) = name
        .strip_prefix("workspace-")
        .and_then(|name| name.split_once('-'))
        .filter(|(digest, _)| digest.len() == 64)
    {
        safe_component(operation, "trash operation ID")?;
        let workspace_id = workspace_identity(path)?;
        let digest = format!("{:x}", Sha256::digest(workspace_id.as_bytes()));
        if trash_digest(expected.as_bytes(), digest.as_bytes()) {
            return Ok(Some(operation));
        }
        return Err(trash_identity_error());
    }
    if let Some(operation) = name.strip_prefix("~artifact-") {
        safe_component(operation, "trash operation ID")?;
        return Ok(Some(operation));
    }
    safe_component(name, "legacy trash operation ID")?;
    Ok(None)
}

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
        if error.code == "workspace_incarnation_mismatch" {
            error
        } else {
            discard_unconfirmed(error.detail)
        }
    })
}

impl RemovalScope<'_> {
    // formal: blocked — Normalize the Path through std::path::Components. | isolation_source_contract
    fn recorded_source<'a>(&'a self, saved: &'a RemovalIsolation) -> Option<&'a Path> {
        let observed = saved.source.as_deref().map(|source| {
            source
                .components()
                .map(|part| part.as_os_str().as_bytes())
                .collect::<Vec<_>>()
        });
        isolation_source(
            self.historical,
            observed.as_deref(),
            self.name.as_bytes(),
            self.workspace_id.as_bytes(),
        )
        .then(|| {
            saved
                .source
                .as_deref()
                .unwrap_or_else(|| Path::new(self.name))
        })
    }

    fn inspect(&self, home: &Path) -> Result<(Presence, Option<PathBuf>)> {
        if self.historical {
            return inspect_location(home, self.workspace_id, self.name);
        }
        let presence = inspect_live(home, self.workspace_id, self.name)?;
        Ok((
            presence,
            (presence == Presence::Original).then(|| home.join(self.name)),
        ))
    }

    // formal: blocked — Decode the Serde record and hold the observed directory identity across durable filesystem operations. | isolation_key_contract
    fn isolate(&self, home: &Path) -> Result<()> {
        let (presence, original) = self.inspect(home)?;
        let control = home.join(".cma");
        let records = control.join("workspace-removals");
        let prefix = if self.historical { "historical-" } else { "" };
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
                if isolation_key(
                    (
                        saved.operation.as_bytes(),
                        saved.workspace_id.as_bytes(),
                        saved.name.as_bytes(),
                    ),
                    (
                        self.operation.as_bytes(),
                        self.workspace_id.as_bytes(),
                        self.name.as_bytes(),
                    ),
                ) && self.recorded_source(&saved).is_some() =>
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
                    if self.historical && presence == Presence::Successor {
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
        if !saved.isolated {
            if !trash::has_legacy_trash_entry(home, &target, self.operation, self.workspace_id)? {
                trash::hold_in_trash(home, &target, self.operation, self.workspace_id)?;
            }
            saved.isolated = true;
            save_cleanup(&marker, &saved)?;
        }
        if self.inspect(home)?.0 == Presence::Original {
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

#[cfg(test)]
#[test]
fn restored_removal_distinguishes_a_successor_from_a_foreign_private_checkout() {
    let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let live = home.join("notes");
    let staging = home.join(".cma/preparing/original");
    let marker = ".git/info/cma-workspace-id";
    fs::create_dir_all(live.join(".git/info")).unwrap();
    fs::write(live.join(marker), "replacement").unwrap();
    assert_eq!(
        inspect_location(&home, "original", "notes").unwrap(),
        (Presence::Successor, None)
    );
    fs::create_dir_all(&staging).unwrap();
    let conflict = inspect_location(&home, "original", "notes").unwrap_err();
    assert_eq!(conflict.code, "workspace_incarnation_ambiguous");
    fs::remove_dir_all(live).unwrap();
    fs::create_dir_all(staging.join(".git/info")).unwrap();
    fs::write(staging.join(marker), "replacement").unwrap();
    assert!(inspect_location(&home, "original", "notes").is_err());
    fs::write(staging.join(marker), "original").unwrap();
    assert_eq!(
        inspect_location(&home, "original", "notes").unwrap(),
        (Presence::Original, Some(staging))
    );
    fs::remove_dir_all(home).unwrap();
}

#[cfg(test)]
#[test]
fn isolation_replay_checks_the_marker_before_releasing_an_absent_checkout() {
    let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let records = home.join(".cma/workspace-removals");
    fs::create_dir_all(&records).unwrap();
    let scope = RemovalScope {
        operation: "purge",
        workspace_id: "original",
        name: "notes",
        historical: true,
    };
    let path = records.join("historical-purge.json");
    for (operation, workspace_id, name, source) in [
        ("purge", "original", "notes", None),
        ("purge", "original", "notes", Some(".cma/preparing/other")),
        ("other", "original", "notes", Some("notes")),
        ("purge", "other", "notes", Some("notes")),
        ("purge", "original", "other", Some("notes")),
    ] {
        let saved = RemovalIsolation {
            operation: operation.into(),
            workspace_id: workspace_id.into(),
            name: name.into(),
            source: source.map(PathBuf::from),
            identity: (2, 3),
            isolated: true,
        };
        fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
        let refusal = scope.isolate(&home).unwrap_err();
        assert_eq!(
            refusal.detail,
            "removal isolation belongs to another workspace"
        );
        assert!(path.exists());
    }
    fs::remove_dir_all(home).unwrap();
}

#[cfg(test)]
#[test]
fn qualified_trash_binds_the_operation_to_the_full_checkout_marker() {
    let checkout = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let marker = checkout.join(".git/info/cma-workspace-id");
    fs::create_dir_all(marker.parent().unwrap()).unwrap();
    let identity = "a".repeat(64);
    fs::write(&marker, &identity).unwrap();
    let digest = format!("{:x}", Sha256::digest(identity.as_bytes()));
    let qualified = format!("workspace-{digest}-remove-1");
    assert_eq!(
        qualified_trash_operation(&qualified, &checkout).unwrap(),
        Some("remove-1")
    );
    fs::write(&marker, "b".repeat(64)).unwrap();
    assert!(qualified_trash_operation(&qualified, &checkout).is_err());
    fs::write(&marker, "a".repeat(65)).unwrap();
    assert!(workspace_identity(&checkout).is_err());
    fs::remove_file(&marker).unwrap();
    assert_eq!(
        qualified_trash_operation("~artifact-remove-2", &checkout).unwrap(),
        Some("remove-2")
    );
    assert_eq!(
        qualified_trash_operation("legacy", &checkout).unwrap(),
        None
    );
    fs::remove_dir_all(checkout).unwrap();
}

#[cfg(test)]
#[test]
fn replay_source_uses_native_components_and_the_recorded_workspace_id() {
    let mut scope = RemovalScope {
        operation: "purge",
        workspace_id: "original",
        name: "notes",
        historical: true,
    };
    let mut saved = RemovalIsolation {
        operation: scope.operation.to_owned(),
        workspace_id: scope.workspace_id.to_owned(),
        name: scope.name.to_owned(),
        source: None,
        identity: (1, 2),
        isolated: true,
    };
    assert!(scope.recorded_source(&saved).is_none());
    for source in [
        "notes",
        "notes//.",
        ".cma/preparing/original",
        ".cma//./removing/original/",
        ".cma/preparing/notes",
        ".cma/removing/foreign",
        ".cma/preparing/original/more",
        "./notes",
        "/notes",
        "../notes",
        ".cma/preparing/../original",
        ".cma/preparing/./original",
    ] {
        saved.source = Some(PathBuf::from(source));
        let native = Path::new(source);
        let published = native == Path::new("notes");
        let private = native == Path::new(".cma/preparing/original")
            || native == Path::new(".cma/removing/original");
        for historical in [false, true] {
            scope.historical = historical;
            let permit = published || (historical && private);
            assert_eq!(
                scope.recorded_source(&saved),
                permit.then_some(native),
                "{source} {historical}"
            );
        }
    }
    scope.historical = false;
    saved.source = None;
    assert_eq!(scope.recorded_source(&saved), Some(Path::new("notes")));
}
