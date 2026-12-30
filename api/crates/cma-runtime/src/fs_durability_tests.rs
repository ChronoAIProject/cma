use super::*;
use std::collections::BTreeSet;
use std::path::PathBuf;

// A conditional storage-recovery model: discard entries without parent sync
// and regular files without file sync. This does not simulate real power loss.
pub(crate) struct Recovery {
    root: PathBuf,
    entries: BTreeSet<PathBuf>,
    files: BTreeSet<PathBuf>,
}

impl Recovery {
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            root: root.canonicalize().unwrap(),
            entries: BTreeSet::new(),
            files: BTreeSet::new(),
        }
    }

    pub(crate) fn directory(&mut self, path: &Path) -> io::Result<()> {
        sync_directory(path)?;
        let path = path.canonicalize()?;
        if path.starts_with(&self.root) {
            for entry in std::fs::read_dir(path)? {
                self.entries.insert(entry?.path());
            }
        }
        Ok(())
    }

    pub(crate) fn file(&mut self, path: &Path, file: &File) -> io::Result<()> {
        file.sync_all()?;
        self.files.insert(path.canonicalize()?);
        Ok(())
    }

    pub(crate) fn recover(&self) {
        let mut directories = vec![self.root.clone()];
        while let Some(directory) = directories.pop() {
            for entry in std::fs::read_dir(directory).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let kind = entry.file_type().unwrap();
                if !self.entries.contains(&path) || (kind.is_file() && !self.files.contains(&path))
                {
                    if kind.is_dir() {
                        std::fs::remove_dir_all(path).unwrap();
                    } else {
                        std::fs::remove_file(path).unwrap();
                    }
                } else if kind.is_dir() {
                    directories.push(path);
                }
            }
        }
    }
}

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-directory-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn directory_chain_repairs_partial_creation_at_every_ancestor() {
    for repair in [false, true] {
        for suffix in ["", "one", "one/two", "one/two/three"] {
            let fixture = Fixture::new();
            let leaf = fixture.0.join("one/two/three/four");
            let failed = fixture.0.join(suffix);
            let mut recovery = Recovery::new(&fixture.0);
            let result = create_dir_all_with(&leaf, &mut |path| {
                if path == failed {
                    Err(io::Error::other("injected directory sync failure"))
                } else {
                    recovery.directory(path)
                }
            });
            assert!(result.is_err());
            assert!(leaf.is_dir(), "mkdir completed before the failed sync");
            let marker = leaf.join("marker");
            recovery
                .file(&marker, &File::create(&marker).unwrap())
                .unwrap();
            // The existing missing-only helper is the negative control: its
            // successful retry alone does not repair the unsynced entries.
            create_dir_all_with(&leaf, &mut |path| recovery.directory(path)).unwrap();
            if repair {
                let mut order = Vec::new();
                sync_directory_chain(&leaf, &mut |path| {
                    order.push(path.to_path_buf());
                    recovery.directory(path)
                })
                .unwrap();
                let expected: Vec<_> = leaf
                    .ancestors()
                    .take_while(|path| path.starts_with(&fixture.0))
                    .map(Path::to_path_buf)
                    .collect();
                assert!(order.starts_with(&expected));
                assert!(order.iter().any(|path| path == Path::new("/")));
            }
            recovery.recover();
            assert_eq!(leaf.is_dir(), repair);
            assert_eq!(marker.is_file(), repair);
        }
    }
}

#[test]
fn directory_chain_syncs_temporary_alias_and_target_ancestors() {
    let fixture = Fixture::new();
    let target = fixture.0.join("physical/nested/temporary");
    std::fs::create_dir_all(&target).unwrap();
    let alias_parent = fixture.0.join("aliases");
    std::fs::create_dir(&alias_parent).unwrap();
    let intermediate = fixture.0.join("alias-targets");
    std::fs::create_dir(&intermediate).unwrap();
    std::os::unix::fs::symlink(&target, intermediate.join("hop")).unwrap();
    let alias = alias_parent.join("temporary");
    std::os::unix::fs::symlink("../alias-targets/hop", &alias).unwrap();
    let leaf = alias.join("checkpoints/tokens");
    std::fs::create_dir_all(&leaf).unwrap();
    let mut recovery = Recovery::new(&fixture.0);
    sync_directory_chain(&leaf, &mut |path| recovery.directory(path)).unwrap();
    recovery.recover();
    assert!(leaf.is_dir());
    assert!(alias.symlink_metadata().unwrap().file_type().is_symlink());
    assert!(intermediate.join("hop").is_dir());
}

#[test]
fn directory_chain_rejects_a_symlink_or_regular_file_at_the_leaf() {
    let fixture = Fixture::new();
    let leaf = fixture.0.join("leaf");
    std::fs::write(&leaf, b"").unwrap();
    assert!(sync_directory_chain(&leaf, &mut sync_directory).is_err());
    std::fs::remove_file(&leaf).unwrap();
    std::os::unix::fs::symlink(&fixture.0, &leaf).unwrap();
    assert!(sync_directory_chain(&leaf, &mut sync_directory).is_err());
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn workspace_sweep_rechecks_lineage_after_interrupted_release() {
    use std::fs;

    use crate::supervisor::Supervisor;
    use crate::workspace_removal_paths::trash_destination;
    use crate::workspace_source::trash;
    for scenario in ["valid", "new-id", "new-inode"] {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let live = home.join("workspace");
        let lineage = ".git/info/cma-workspace-id";
        fs::create_dir_all(live.join(".git/info")).unwrap();
        fs::write(live.join(lineage), "original").unwrap();
        let target = trash::OwnedPath::capture(&home, &live).unwrap();
        let operation = "fixture";
        trash::hold_in_trash(&home, &target, operation, "original").unwrap();
        let root = home.join(".trash");
        let relative = Path::new("workspace");
        let held =
            trash_destination(&root, relative, target.identity(), operation, None, true).unwrap();
        let ready = trash_destination(
            &root,
            relative,
            target.identity(),
            operation,
            Some("original"),
            false,
        )
        .unwrap();
        let changed = held.clone();
        let saved = home.join("original-checkout");
        Supervisor::set_workspace_discard_hook(&held, move || {
            if scenario == "new-inode" {
                fs::rename(&changed, saved).unwrap();
                fs::create_dir_all(changed.join(".git/info")).unwrap();
            }
            if scenario != "valid" {
                let workspace_id = if scenario == "new-id" {
                    "successor"
                } else {
                    "original"
                };
                fs::write(changed.join(lineage), workspace_id).unwrap();
            }
        });
        if scenario == "valid" {
            fail_rename_sync_for_test(&held, std::io::ErrorKind::Other);
        }
        assert!(trash::release_held_trash(&home, &target, operation, "original").is_err());
        assert_eq!(ready.is_dir(), scenario == "valid");
        let released = trash::release_held_trash(&home, &target, operation, "original");
        let swept = trash::SweepCursor::default().sweep(&home, 1).unwrap();
        if scenario == "valid" {
            released.unwrap();
            assert_eq!(swept, 1);
            trash::release_held_trash(&home, &target, operation, "original").unwrap();
        } else {
            assert!(released.is_err());
            assert_eq!(swept, 0);
            assert!(held.is_dir());
        }
        fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn v4_trash_invalid_entry_does_not_starve_later_batches() {
    use crate::workspace_removal_paths::{isolate_fixture, trash_root};
    use crate::workspace_source::trash::{OwnedPath, SweepCursor};
    use std::fs;

    let home = std::env::temp_dir().join(format!("cma-trash-batches-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&home).unwrap();
    let suspect = trash_root(&home).unwrap().join("invalid");
    fs::create_dir(&suspect).unwrap();
    fs::write(suspect.join("retained"), b"suspect").unwrap();
    let mut moved = Vec::new();
    for index in 0..7 {
        let path = home.join(format!("resource-{index}"));
        fs::create_dir(&path).unwrap();
        let owned = OwnedPath::capture(&home, &path).unwrap();
        moved.push(isolate_fixture(&home, &path, &owned, &"c".repeat(64)));
    }
    let mut cursor = SweepCursor::default();
    let mut total = 0;
    for _ in 0..8 {
        let count = cursor.sweep(&home, 2).unwrap();
        assert!(count <= 2);
        total += count;
    }
    assert_eq!(total, 7);
    assert!(moved.iter().all(|path| !path.exists()));
    assert_eq!(fs::read(suspect.join("retained")).unwrap(), b"suspect");
    fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_trash_sweeper_cannot_remove_immediate_namesake() {
    use crate::workspace_removal_paths::isolate_fixture;
    use crate::workspace_source::trash::{run_sweeper, OwnedPath};
    use std::{fs, time::Duration};

    let home = std::env::temp_dir().join(format!("cma-trash-worker-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&home).unwrap();
    let live = home.join("resource");
    fs::create_dir(&live).unwrap();
    let target = OwnedPath::capture(&home, &live).unwrap();
    let moved = isolate_fixture(&home, &live, &target, &"b".repeat(64));
    fs::create_dir(&live).unwrap();
    fs::write(live.join("successor"), b"retained").unwrap();
    let (shutdown, receiver) = tokio::sync::watch::channel(false);
    let worker = tokio::spawn(run_sweeper(home.clone(), None, receiver));
    tokio::time::timeout(Duration::from_secs(5), async {
        while moved.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    shutdown.send(true).unwrap();
    worker.await.unwrap();
    assert_eq!(fs::read(live.join("successor")).unwrap(), b"retained");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn workspace_removal_reopens_predecessor_isolation_records() {
    use crate::workspace_removal_paths::trash_destination;
    use crate::workspace_source::trash::{remove_workspace, OwnedPath, SweepCursor};
    use cma_runtime_wire::wire::v4::RemoveWorkspacePayload;
    use std::fs;

    for (phase, isolated) in [
        ("live", false),
        ("held", false),
        ("ready", false),
        ("held", true),
        ("ready", true),
        ("swept", true),
        ("swept", false),
    ] {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let live = home.join("workspace");
        fs::create_dir_all(live.join(".git/info")).unwrap();
        fs::write(live.join(".git/info/cma-workspace-id"), "original").unwrap();
        let target = OwnedPath::capture(&home, &live).unwrap();
        let operation = "a".repeat(64);
        let trash = home.join(".trash");
        fs::create_dir(&trash).unwrap();
        let records = home.join(".cma/workspace-removals");
        fs::create_dir_all(&records).unwrap();
        let marker = records.join(format!("{operation}.json"));
        let previous = serde_json::json!({
            "rt_op_id": operation, "workspace_id": "original", "name": "workspace",
            "identity": target.identity(), "isolated": isolated,
        });
        fs::write(&marker, serde_json::to_vec(&previous).unwrap()).unwrap();
        if phase == "swept" {
            fs::remove_dir_all(&live).unwrap();
        } else if phase != "live" {
            let legacy = trash_destination(
                &trash,
                Path::new("workspace"),
                target.identity(),
                &operation,
                None,
                phase == "held",
            )
            .unwrap();
            fs::rename(&live, legacy).unwrap();
        }
        let request = RemoveWorkspacePayload {
            rt_op_id: operation,
            workspace_id: "original".into(),
            name: "workspace".into(),
            agent_slots: Vec::new(),
        };
        let outcome = remove_workspace(&home, &request);
        if phase == "swept" && !isolated {
            assert!(outcome.unwrap_err().retryable);
            assert!(marker.is_file());
        } else {
            outcome.unwrap();
            assert!(!live.exists());
            assert!(!marker.exists());
            assert_eq!(
                SweepCursor::default().sweep(&home, 4).unwrap(),
                usize::from(phase != "swept")
            );
        }
        fs::remove_dir_all(home).unwrap();
    }
}

#[cfg(target_os = "linux")]
#[test]
fn trash_shared_move_keeps_entry_private_until_verified() {
    use crate::supervisor::Supervisor;
    use crate::workspace_journal::SharedMove;
    use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath, SweepCursor};
    use std::fs;

    let home = Fixture::new();
    for source in ["workspace", ".cma/agents/slot/home"] {
        let live = home.0.join(source);
        fs::create_dir_all(&live).unwrap();
        if source == "workspace" {
            fs::create_dir_all(live.join(".git/info")).unwrap();
            fs::write(live.join(".git/info/cma-workspace-id"), "original").unwrap();
        }
        let root = home.0.join(".trash");
        let target = OwnedPath::capture(&home.0, &live).unwrap();
        let private = SharedMove {
            relative: source.into(),
            workspace: (source == "workspace").then(|| "original".into()),
            operation: "isolate".into(),
            identity: target.identity(),
        }
        .private(&root)
        .unwrap();
        let observed = private.clone();
        let sweep_home = home.0.clone();
        Supervisor::set_workspace_discard_hook(&private, move || {
            assert!(observed.is_dir());
            assert_eq!(SweepCursor::default().sweep(&sweep_home, 8).unwrap(), 0);
            assert!(observed.is_dir());
        });
        atomic_move_to_trash(&home.0, &target, "isolate").unwrap();
        assert!(!live.exists());
        assert!(!private.exists());
        assert_eq!(SweepCursor::default().sweep(&home.0, 8).unwrap(), 1);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn trash_shared_move_recovers_private_entries_without_replay() {
    use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath, SweepCursor};
    use std::fs;

    for source in [
        "workspace",
        ".cma/agents/slot/home",
        "workspace/.worktrees/tree",
        "workspace/.git/worktrees/registration",
    ] {
        for failed in [io::ErrorKind::Interrupted, io::ErrorKind::Other] {
            let home = Fixture::new();
            let live = home.0.join(source);
            fs::create_dir_all(&live).unwrap();
            if source == "workspace" {
                fs::create_dir_all(live.join(".git/info")).unwrap();
                fs::write(live.join(".git/info/cma-workspace-id"), "original").unwrap();
            }
            let target = OwnedPath::capture(&home.0, &live).unwrap();
            fail_rename_sync_for_test(&live, failed);
            assert!(atomic_move_to_trash(&home.0, &target, "isolate").is_err());
            assert!(!live.exists());
            fs::create_dir_all(&live).unwrap();
            fs::write(live.join("successor"), "preserved").unwrap();
            let mut cursor = SweepCursor::default();
            let reclaimed: usize = (0..3).map(|_| cursor.sweep(&home.0, 8).unwrap()).sum();
            assert_eq!(reclaimed, 1, "{source}, {failed:?}");
            assert_eq!(fs::read_dir(home.0.join(".trash")).unwrap().count(), 0);
            assert_eq!(fs::read(live.join("successor")).unwrap(), b"preserved");
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn trash_resumes_partial_reclamation_and_preserves_live_namesake() {
    use crate::supervisor::Supervisor;
    use crate::workspace_journal::reclaim_path;
    use crate::workspace_removal_paths::trash_destination;
    use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath, SweepCursor};
    use std::fs;

    let home = Fixture::new();
    let live = home.0.join("workspace");
    fs::create_dir_all(live.join(".git/info")).unwrap();
    fs::write(live.join(".git/info/cma-workspace-id"), "original").unwrap();
    fs::write(live.join("old"), "retired contents").unwrap();
    let target = OwnedPath::capture(&home.0, &live).unwrap();
    atomic_move_to_trash(&home.0, &target, "partial").unwrap();
    let ready = trash_destination(
        &home.0.join(".trash"),
        Path::new("workspace"),
        target.identity(),
        "partial",
        Some("original"),
        false,
    )
    .unwrap();
    let isolated = reclaim_path(&ready).unwrap();
    let interrupted = isolated.clone();
    Supervisor::set_workspace_discard_hook(&isolated, move || {
        fs::remove_dir_all(interrupted.join(".git")).unwrap();
        fail_remove_tree_for_test(&interrupted);
    });
    assert_eq!(SweepCursor::default().sweep(&home.0, 1).unwrap(), 0);
    assert!(!ready.exists());
    assert!(!isolated.join(".git").exists());
    assert!(isolated.join("old").is_file());
    fs::create_dir_all(live.join(".git/info")).unwrap();
    fs::write(live.join(".git/info/cma-workspace-id"), "successor").unwrap();
    assert_eq!(SweepCursor::default().sweep(&home.0, 8).unwrap(), 1);
    assert!(!isolated.exists());
    assert_eq!(
        fs::read(live.join(".git/info/cma-workspace-id")).unwrap(),
        b"successor"
    );
}
