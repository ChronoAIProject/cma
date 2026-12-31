use super::*;
use cma_runtime_wire::agent_filesystem::{AgentFileRenameReceipt, AgentFileRenameRequest};
use std::os::unix::fs::{symlink, PermissionsExt as _};
use std::{sync::mpsc, thread, time::Duration};

#[cfg(target_os = "linux")]
#[path = "agent_filesystem/file_mode_tests.rs"]
mod file_mode;

#[test]
fn occupied_file_stages_retry_without_changing_destination() {
    use crate::agent_attachment::{held_staging_probe, staging_name};
    let fixture = Fixture::new();
    let request = fixture.request("new-file", b"content", None);
    let content_sha256 = digest(b"content");
    let identity = serde_json::to_vec(&(
        &request.boot_id,
        &request.path,
        &request.expected_sha256,
        &content_sha256,
    ))
    .unwrap();
    let prefix = format!(".cma-write-{}", digest(&identity));
    let (_probe_guard, probe) = held_staging_probe();
    for attempt in probe {
        std::fs::write(
            fixture.0.home.join(staging_name(&prefix, attempt)),
            b"retained",
        )
        .unwrap();
    }
    assert!(write(&fixture.0, request.clone()).unwrap_err().retryable);
    assert!(!fixture.0.home.join("new-file").exists());
    write(&fixture.0, request).unwrap();
    assert_eq!(
        std::fs::read(fixture.0.home.join("new-file")).unwrap(),
        b"content"
    );
    assert_eq!(
        std::fs::read(fixture.0.home.join(&prefix)).unwrap(),
        b"retained"
    );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn a_platform_without_verified_acl_inspection_refuses_to_replace() {
    let mut fixture = Fixture::new();
    fixture.0.preserve_file_mode = true;
    let original = fixture.write("edit", b"before", None).unwrap();
    let error = fixture
        .write("edit", b"after", Some(original.sha256))
        .unwrap_err();
    assert_eq!(error.detail, "cannot preserve existing file access policy");
    assert_eq!(
        fixture.read("edit", 20).unwrap().content().unwrap(),
        b"before"
    );
}

struct Fixture(RuntimeConfig);
impl Fixture {
    fn new() -> Self {
        let home =
            std::env::temp_dir().join(format!("cma-files-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir(&home).unwrap();
        Self(RuntimeConfig::for_test(home))
    }
    fn write(
        &self,
        path: &str,
        bytes: &[u8],
        expected: Option<String>,
    ) -> Result<AgentFileWriteReceipt> {
        write(&self.0, self.request(path, bytes, expected))
    }
    fn request(&self, path: &str, bytes: &[u8], expected: Option<String>) -> AgentFileWriteRequest {
        AgentFileWriteRequest {
            owner_access: true,
            protected_paths: Vec::new(),
            sandbox_id: self.0.sandbox_id.clone(),
            runtime_generation: self.0.generation,
            boot_id: "a".repeat(32),
            path: path.into(),
            expected_sha256: expected,
            content_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
            directory: false,
        }
    }
    fn read(&self, path: &str, max_bytes: u64) -> Result<AgentFileReadReceipt> {
        read(
            &self.0,
            AgentFileReadRequest {
                owner_access: true,
                protected_paths: Vec::new(),
                sandbox_id: self.0.sandbox_id.clone(),
                runtime_generation: self.0.generation,
                boot_id: "a".repeat(32),
                home_identity: None,
                path: path.into(),
                max_bytes,
            },
        )
    }
    fn list(&self, path: &str) -> Result<AgentFileListReceipt> {
        list(
            &self.0,
            AgentFileListRequest {
                owner_access: true,
                protected_paths: Vec::new(),
                sandbox_id: self.0.sandbox_id.clone(),
                runtime_generation: self.0.generation,
                boot_id: "a".repeat(32),
                path: path.into(),
            },
        )
    }
    fn delete(&self, path: &str, recursive: bool) -> Result<AgentFileDeleteReceipt> {
        delete(
            &self.0,
            AgentFileDeleteRequest {
                owner_access: true,
                protected_paths: Vec::new(),
                sandbox_id: self.0.sandbox_id.clone(),
                runtime_generation: self.0.generation,
                boot_id: "a".repeat(32),
                path: path.into(),
                recursive,
            },
        )
    }
    fn rename(&self, path: &str, new_path: &str) -> Result<AgentFileRenameReceipt> {
        crate::agent_filesystem::rename_file(
            &self.0,
            AgentFileRenameRequest {
                owner_access: true,
                protected_paths: Vec::new(),
                sandbox_id: self.0.sandbox_id.clone(),
                runtime_generation: self.0.generation,
                boot_id: "a".repeat(32),
                path: path.into(),
                new_path: new_path.into(),
            },
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0.home);
    }
}

#[test]
fn concurrent_creates_keep_the_winner_and_report_name_taken() {
    let fixture = Fixture::new();
    let path = "notes.txt";
    let first = b"first complete file";
    let second = b"second candidate with different bytes";
    let (first_ready, wait_for_first) = mpsc::channel();
    let (second_ready, wait_for_second) = mpsc::channel();
    let rendezvous_timeout = Duration::from_secs(10);
    let (first_result, second_result) = thread::scope(|scope| {
        let create = |bytes: &[u8], ready: mpsc::Sender<()>, peer_ready: mpsc::Receiver<()>| {
            write_with_hooks(
                &fixture.0,
                fixture.request(path, bytes, None),
                existing_file::set_mode,
                |_, _| {
                    ready.send(()).expect("other writer still running");
                    peer_ready
                        .recv_timeout(rendezvous_timeout)
                        .expect("both writers must stage their bytes before either publishes");
                },
            )
        };
        let a = scope.spawn(move || create(first, first_ready, wait_for_second));
        let b = scope.spawn(move || create(second, second_ready, wait_for_first));
        (a.join().unwrap(), b.join().unwrap())
    });
    let (winner, loser, receipt, refusal) = match (first_result, second_result) {
        (Ok(receipt), Err(refusal)) => (first.as_slice(), second.as_slice(), receipt, refusal),
        (Err(refusal), Ok(receipt)) => (second.as_slice(), first.as_slice(), receipt, refusal),
        results => panic!("expected one successful create: {results:?}"),
    };
    assert_eq!(refusal.code, "file_name_taken");
    assert_eq!(receipt.sha256, digest(winner));
    assert_eq!(std::fs::read(fixture.0.home.join(path)).unwrap(), winner);
    let entries: Vec<_> = std::fs::read_dir(&fixture.0.home)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, [path]);

    let retry = fixture.write("other.txt", loser, None).unwrap();
    assert_eq!(retry.sha256, digest(loser));
    let replay = fixture.write(path, winner, None).unwrap();
    assert_eq!(replay.sha256, receipt.sha256);
    let edited = fixture
        .write(path, loser, Some(receipt.sha256.clone()))
        .unwrap();
    assert_eq!(edited.sha256, digest(loser));
    assert_eq!(
        fixture
            .write(path, winner, Some(receipt.sha256))
            .unwrap_err()
            .code,
        "file_conflict"
    );
    assert_eq!(std::fs::read(fixture.0.home.join(path)).unwrap(), loser);
}

#[test]
fn exclusive_publication_io_failure_is_not_a_name_collision() {
    let fixture = Fixture::new();
    let error = write_with_hooks(
        &fixture.0,
        fixture.request("notes.txt", b"unpublished", None),
        existing_file::set_mode,
        |parent, stage_name| unlink(parent, stage_name, false).unwrap(),
    )
    .unwrap_err();
    assert_eq!(error.code, "file_not_found");
    assert!(std::fs::read_dir(&fixture.0.home).unwrap().next().is_none());
}

#[test]
fn hidden_binary_files_round_trip_and_save_requires_current_version() {
    let fixture = Fixture::new();
    let original = fixture
        .write(".codex/session.dat", &[0, 255, 37], None)
        .unwrap();
    assert_eq!(fixture.list("").unwrap().entries[0].name, ".codex");
    assert!(fixture.list("").unwrap().entries[0].hidden);
    let read = fixture.read(".codex/session.dat", 1024).unwrap();
    assert_eq!(read.content().unwrap(), [0, 255, 37]);
    assert_eq!(read.sha256, original.sha256);
    assert_eq!(
        fixture
            .write(".codex/session.dat", b"", None)
            .unwrap_err()
            .code,
        "file_name_taken"
    );
    assert_eq!(
        fixture
            .read(".codex/session.dat", 1024)
            .unwrap()
            .content()
            .unwrap(),
        [0, 255, 37]
    );
    let changed = fixture
        .write(".codex/session.dat", b"new", Some(original.sha256.clone()))
        .unwrap();
    assert_eq!(
        fixture
            .write(".codex/session.dat", b"stale", Some(original.sha256))
            .unwrap_err()
            .code,
        "file_conflict"
    );
    assert_eq!(
        fixture.read(".codex/session.dat", 1024).unwrap().sha256,
        changed.sha256
    );
    assert_eq!(
        fixture
            .write("missing", b"x", Some(changed.sha256))
            .unwrap_err()
            .code,
        "file_conflict"
    );
}

#[test]
fn traversal_symlinks_and_hard_links_never_reveal_or_modify_outside_files() {
    let fixture = Fixture::new();
    let outside = Fixture::new();
    outside.write("secret", b"private", None).unwrap();
    symlink(&outside.0.home, fixture.0.home.join("escape")).unwrap();
    symlink(
        outside.0.home.join("secret"),
        fixture.0.home.join("secret-link"),
    )
    .unwrap();
    std::fs::hard_link(
        outside.0.home.join("secret"),
        fixture.0.home.join("hard-link"),
    )
    .unwrap();
    assert_eq!(
        fixture
            .list("")
            .unwrap()
            .entries
            .iter()
            .filter(|e| e.kind == AgentFileKind::Symlink)
            .count(),
        2
    );
    for path in [
        "/etc/passwd",
        "../secret",
        "escape/secret",
        "secret-link",
        "hard-link",
    ] {
        assert!(fixture.read(path, 1024).is_err(), "{path}");
        assert!(fixture.write(path, b"changed", None).is_err(), "{path}");
    }
    assert!(fixture.list("escape").is_err());
    fixture.delete("secret-link", false).unwrap();
    fixture.delete("escape", true).unwrap();
    assert_eq!(
        std::fs::read(outside.0.home.join("secret")).unwrap(),
        b"private"
    );
    assert!(fixture.delete("", true).is_err());
}

#[test]
fn large_files_are_bounded_and_directory_lists_do_not_read_content() {
    let fixture = Fixture::new();
    let file = File::create(fixture.0.home.join("large.bin")).unwrap();
    file.set_len(MAX_AGENT_FILE_BYTES + 1).unwrap();
    let list = fixture.list("").unwrap();
    assert_eq!(list.entries[0].size_bytes, MAX_AGENT_FILE_BYTES + 1);
    assert!(list.entries[0].sha256.is_none());
    assert_eq!(
        fixture
            .read("large.bin", MAX_AGENT_FILE_BYTES)
            .unwrap_err()
            .code,
        "file_too_large"
    );
    assert!(fixture.read("large.bin", MAX_AGENT_FILE_BYTES + 1).is_err());
}

#[test]
fn rename_preserves_contents_and_refuses_an_existing_destination() {
    let fixture = Fixture::new();
    fixture.write("notes.txt", b"keep this", None).unwrap();
    fixture.write("already.txt", b"leave this", None).unwrap();

    let receipt = fixture.rename("notes.txt", "notes-old.txt").unwrap();
    assert_eq!(receipt.path, "notes.txt");
    assert_eq!(receipt.new_path, "notes-old.txt");
    assert_eq!(
        fixture
            .read("notes-old.txt", 1024)
            .unwrap()
            .content()
            .unwrap(),
        b"keep this"
    );
    assert_eq!(
        fixture.read("notes.txt", 1024).unwrap_err().code,
        "file_not_found"
    );
    assert_eq!(
        fixture
            .rename("notes-old.txt", "already.txt")
            .unwrap_err()
            .code,
        "file_name_taken"
    );
    assert_eq!(
        fixture
            .read("notes-old.txt", 1024)
            .unwrap()
            .content()
            .unwrap(),
        b"keep this"
    );
}

#[test]
fn rename_refuses_linked_or_symlink_sources_before_moving_either_entry() {
    let fixture = Fixture::new();
    let home = &fixture.0.home;
    fixture.write("notes.txt", b"keep this", None).unwrap();
    std::fs::hard_link(home.join("notes.txt"), home.join("hard-link")).unwrap();
    symlink("notes.txt", home.join("symbolic-link")).unwrap();

    for name in ["hard-link", "symbolic-link"] {
        let error = fixture.rename(name, "moved").unwrap_err();
        assert_eq!(error.code, "filesystem_rejected");
        assert_eq!(error.detail, "path is not a single-link regular file");
        assert!(!home.join("moved").exists());
        assert!(home.join(name).symlink_metadata().is_ok());
    }
    assert_eq!(std::fs::read(home.join("notes.txt")).unwrap(), b"keep this");
}

#[test]
fn deletion_checks_identity_before_protected_scope_and_keeps_the_tree() {
    let fixture = Fixture::new();
    fixture.write("parent/private", b"preserve this", None).unwrap();
    let mut request = AgentFileDeleteRequest {
        owner_access: false,
        protected_paths: vec!["parent/private".into()],
        sandbox_id: fixture.0.sandbox_id.clone(),
        runtime_generation: fixture.0.generation + 1,
        boot_id: "a".repeat(32),
        path: "parent".into(),
        recursive: true,
    };
    let error = delete(&fixture.0, request.clone()).unwrap_err();
    assert_eq!(error.detail, "filesystem request does not name this runtime");

    request.runtime_generation = fixture.0.generation;
    request.recursive = false;
    let error = delete(&fixture.0, request).unwrap_err();
    assert_eq!(error.detail, "runtime credentials and control files are not shared");
    assert_eq!(std::fs::read(fixture.0.home.join("parent/private")).unwrap(), b"preserve this");
}

#[test]
fn directory_stream_reaches_clean_eof_even_with_stale_errno() {
    let fixture = Fixture::new();
    std::fs::write(fixture.0.home.join("child"), b"keep this").unwrap();
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(&fixture.0.home)
        .unwrap();
    let mut reached_eof = false;
    // SAFETY: this reader preserves readdir's stream and entry lifetime.
    let entries = unsafe {
        io::names_with(&directory, |stream| {
            assert_eq!(errno::errno().0, 0);
            let entry = libc::readdir(stream);
            if entry.is_null() {
                reached_eof = true;
                assert_eq!(errno::errno().0, 0);
            } else {
                errno::set_errno(errno::Errno(libc::EIO));
            }
            entry
        })
    }
    .unwrap();
    assert!(reached_eof);
    assert_eq!(entries, ["child"]);
}

#[test]
fn recursive_removal_keeps_children_when_directory_read_fails_after_first_entry() {
    use std::ffi::CStr;
    use std::ptr;

    let fixture = Fixture::new();
    fixture.write("parent/first", b"keep first", None).unwrap();
    fixture.write("parent/second", b"keep second", None).unwrap();
    let root = root(&fixture.0).unwrap();
    let mut observed_child = false;
    let mut failed_after_child = false;
    let mut remaining = MAX_AGENT_FILE_ENTRIES;
    let error = remove(
        &root,
        "parent",
        true,
        &mut remaining,
        0,
        &mut |directory| {
            // SAFETY: the injected failure follows readdir's null-and-errno contract.
            unsafe {
                io::names_with(directory, |stream| {
                    assert_eq!(errno::errno().0, 0);
                    if observed_child {
                        failed_after_child = true;
                        errno::set_errno(errno::Errno(libc::EIO));
                        return ptr::null_mut();
                    }
                    let entry = libc::readdir(stream);
                    if !entry.is_null() {
                        let name = CStr::from_ptr((*entry).d_name.as_ptr());
                        observed_child = !matches!(name.to_bytes(), b"." | b"..");
                    }
                    entry
                })
            }
        },
    )
    .unwrap_err();

    assert!(failed_after_child);
    assert!(error.retryable);
    assert_eq!(error.code, "filesystem_io");
    assert_eq!(error.detail, "filesystem operation failed");
    assert_eq!(
        std::fs::read(fixture.0.home.join("parent/first")).unwrap(),
        b"keep first"
    );
    assert_eq!(
        std::fs::read(fixture.0.home.join("parent/second")).unwrap(),
        b"keep second"
    );
}

#[test]
fn directories_create_delete_and_executable_permission_survives_edit() {
    let fixture = Fixture::new();
    let request = AgentFileWriteRequest {
        owner_access: true,
        protected_paths: Vec::new(),
        sandbox_id: fixture.0.sandbox_id.clone(),
        runtime_generation: fixture.0.generation,
        boot_id: "a".repeat(32),
        path: "new/empty".into(),
        expected_sha256: None,
        content_base64: String::new(),
        directory: true,
    };
    write(&fixture.0, request.clone()).unwrap();
    write(&fixture.0, request).unwrap();
    assert!(fixture.0.home.join("new/empty").is_dir());
    let first = fixture.write("new/run.sh", b"echo first", None).unwrap();
    std::fs::set_permissions(
        fixture.0.home.join("new/run.sh"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    fixture
        .write("new/run.sh", b"echo second", Some(first.sha256))
        .unwrap();
    assert_eq!(
        std::fs::metadata(fixture.0.home.join("new/run.sh"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert!(fixture.delete("new", false).is_err());
    fixture.delete("new", true).unwrap();
    assert!(!fixture.0.home.join("new").exists());
}

#[test]
fn repeated_symlink_swaps_cannot_escape_descriptor_confinement() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let fixture = Fixture::new();
    let outside = Fixture::new();
    outside.write("secret", b"outside", None).unwrap();
    fixture.write("safe/secret", b"inside", None).unwrap();
    let root = fixture.0.home.clone();
    let outside_root = outside.0.home.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
    let worker = std::thread::spawn(move || {
        while !worker_stop.load(Ordering::Relaxed) {
            let _ = std::fs::rename(root.join("safe"), root.join("parked"));
            let _ = symlink(&outside_root, root.join("safe"));
            let _ = std::fs::remove_file(root.join("safe"));
            let _ = std::fs::rename(root.join("parked"), root.join("safe"));
        }
    });
    for _ in 0..200 {
        if let Ok(read) = fixture.read("safe/secret", 1024) {
            assert_eq!(read.content().unwrap(), b"inside");
        }
    }
    stop.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}

#[test]
fn shared_gate_requires_a_retained_home_for_an_otherwise_allowed_path() {
    let mut fixture = Fixture::new();
    let path = "ordinary.txt";
    let protected = vec!["private.txt".to_owned()];
    fixture.0.home_identity = None;
    assert!(check_scope(&fixture.0, false, &protected, path, false).is_ok());
    assert!(!may_read_under_shared_gate(&fixture.0, &protected, path));

    fixture.0.home_identity = Some("a".repeat(43));
    assert!(may_read_under_shared_gate(&fixture.0, &protected, path));
    assert!(!may_read_under_shared_gate(&fixture.0, &protected, "private.txt"));
}

#[test]
fn shared_files_hide_control_credentials_and_refuse_ancestor_deletion() {
    let fixture = Fixture::new();
    fixture
        .write("cma/.cma/provider/identity.json", b"private custody", None)
        .unwrap();
    fixture
        .write("cma/.provider/auth.json", b"private provider", None)
        .unwrap();
    fixture
        .write("cma/.notes", b"shared dotfile", None)
        .unwrap();
    let protected_paths = vec!["cma/.provider/auth.json".to_string()];
    let listing = list(
        &fixture.0,
        AgentFileListRequest {
            owner_access: false,
            protected_paths: protected_paths.clone(),
            sandbox_id: fixture.0.sandbox_id.clone(),
            runtime_generation: fixture.0.generation,
            boot_id: "a".repeat(32),
            path: "cma".into(),
        },
    )
    .unwrap();
    assert!(listing.entries.iter().any(|entry| entry.name == ".notes"));
    assert!(!listing.entries.iter().any(|entry| entry.name == ".cma"));
    for path in ["cma/.cma/provider/identity.json", "cma/.provider/auth.json"] {
        assert!(read(
            &fixture.0,
            AgentFileReadRequest {
                owner_access: false,
                protected_paths: protected_paths.clone(),
                sandbox_id: fixture.0.sandbox_id.clone(),
                runtime_generation: fixture.0.generation,
                boot_id: "a".repeat(32),
                home_identity: None,
                path: path.into(),
                max_bytes: 1024,
            }
        )
        .is_err());
        assert!(write(
            &fixture.0,
            AgentFileWriteRequest {
                owner_access: false,
                protected_paths: protected_paths.clone(),
                sandbox_id: fixture.0.sandbox_id.clone(),
                runtime_generation: fixture.0.generation,
                boot_id: "a".repeat(32),
                path: path.into(),
                content_base64: String::new(),
                expected_sha256: None,
                directory: false,
            }
        )
        .is_err());
    }
    assert!(delete(
        &fixture.0,
        AgentFileDeleteRequest {
            owner_access: false,
            protected_paths,
            sandbox_id: fixture.0.sandbox_id.clone(),
            runtime_generation: fixture.0.generation,
            boot_id: "a".repeat(32),
            path: "cma".into(),
            recursive: true,
        }
    )
    .is_err());
    assert_eq!(
        fixture
            .read("cma/.cma/provider/identity.json", 1024)
            .unwrap()
            .content()
            .unwrap(),
        b"private custody"
    );
}
