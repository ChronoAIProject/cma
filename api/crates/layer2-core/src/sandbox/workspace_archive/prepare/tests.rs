use std::io::{Cursor, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use sha2::{Digest as _, Sha256};
use zip::write::SimpleFileOptions;

use super::super::source::tests::test_selection;
use super::*;

const BINARY: &[u8] = &[0, 0x7f, 0x80, 0xff];

#[derive(Default)]
struct Source {
    main_lists: AtomicUsize,
    reads: AtomicUsize,
    checks: AtomicUsize,
    changed_bytes: bool,
    changed_inventory: bool,
    unsafe_path: Option<&'static str>,
    revoked: AtomicBool,
}

#[async_trait::async_trait]
impl WorkspaceArchiveReadScope for Source {
    async fn check_current(&self) -> Result<(), ArchiveSourceError> {
        self.checks.fetch_add(1, Ordering::Relaxed);
        if self.revoked.load(Ordering::Relaxed) {
            return Err(ArchiveSourceError::OwnerSessionRequired);
        }
        Ok(())
    }

    async fn list(
        &self,
        root: &ArchiveRoot,
        path: &str,
        _: usize,
    ) -> Result<ArchiveDirectory, ArchiveSourceError> {
        let entries = if path == "empty" || root.worktree_id().is_some() {
            Vec::new()
        } else {
            assert!(path.is_empty(), "excluded directories cannot be traversed");
            let pass = self.main_lists.fetch_add(1, Ordering::Relaxed);
            let mut entries = vec![
                source_entry("data.bin", ArchiveEntryKind::File, 4),
                source_entry(".codex", ArchiveEntryKind::Directory, 0),
                source_entry(".env.fixture", ArchiveEntryKind::File, 42),
                source_entry(".worktrees", ArchiveEntryKind::Directory, 0),
                source_entry(".git", ArchiveEntryKind::Directory, 0),
                source_entry("empty", ArchiveEntryKind::Directory, 0),
                source_entry("external", ArchiveEntryKind::Symlink, 0),
            ];
            if self.changed_inventory && pass == 1 {
                entries.pop();
                entries.pop();
            }
            if let Some(path) = self.unsafe_path {
                entries.push(source_entry(path, ArchiveEntryKind::File, 4));
            }
            entries
        };
        Ok(ArchiveDirectory {
            path: path.into(),
            entries,
        })
    }

    async fn read(
        &self,
        root: &ArchiveRoot,
        path: &str,
        max_bytes: u64,
    ) -> Result<ArchiveFile, ArchiveSourceError> {
        assert!(root.worktree_id().is_none());
        assert_eq!(path, "data.bin");
        assert_eq!(max_bytes, BINARY.len() as u64);
        let reads = self.reads.fetch_add(1, Ordering::Relaxed);
        let mut content = BINARY.to_vec();
        if self.changed_bytes && reads == 1 {
            content.reverse();
        }
        Ok(ArchiveFile {
            path: path.into(),
            sha256: sha256(&content),
            content,
        })
    }
}

fn source_entry(path: &str, kind: ArchiveEntryKind, size_bytes: u64) -> ArchiveSourceEntry {
    ArchiveSourceEntry {
        path: path.into(),
        kind,
        size_bytes,
    }
}

struct ZipFixture<'a> {
    writer: zip::ZipWriter<Cursor<Vec<u8>>>,
    revoke_on_finish: Option<&'a AtomicBool>,
}

impl<'a> ZipFixture<'a> {
    fn new(revoke_on_finish: Option<&'a AtomicBool>) -> Self {
        Self {
            writer: zip::ZipWriter::new(Cursor::new(Vec::new())),
            revoke_on_finish,
        }
    }

    fn write_file(&mut self, path: &str, bytes: &[u8]) {
        self.writer
            .start_file(path, SimpleFileOptions::default())
            .unwrap();
        self.writer.write_all(bytes).unwrap();
    }
}

#[async_trait::async_trait]
impl ArchiveAssembler for ZipFixture<'_> {
    type Artifact = Vec<u8>;

    async fn append(
        &mut self,
        path: &str,
        kind: ArchiveEntryKind,
        bytes: &[u8],
    ) -> Result<(), ArchivePrepareError> {
        if kind == ArchiveEntryKind::Directory {
            self.writer
                .add_directory(format!("{path}/"), SimpleFileOptions::default())
                .unwrap();
        } else {
            self.write_file(path, bytes);
        }
        Ok(())
    }

    async fn finish(
        mut self,
        manifest: EncodedArchiveManifest,
    ) -> Result<Self::Artifact, ArchivePrepareError> {
        self.write_file("manifest.json", &manifest.json);
        self.write_file(
            "manifest.sha256",
            format!("{}  manifest.json\n", manifest.sha256).as_bytes(),
        );
        if let Some(revoked) = self.revoke_on_finish {
            revoked.store(true, Ordering::Relaxed);
        }
        Ok(self.writer.finish().unwrap().into_inner())
    }
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn unzip(archive: &mut zip::ZipArchive<Cursor<Vec<u8>>>, path: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    archive
        .by_name(path)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    bytes
}

#[tokio::test]
async fn copies_binary_and_empty_roots_into_verified_manifest_and_zip() {
    let selection = test_selection().await;
    let source = Source::default();
    let prepared = prepare_archive(&selection, &source, ZipFixture::new(None), deadline())
        .await
        .unwrap();
    assert_eq!(source.reads.load(Ordering::Relaxed), 2);
    assert_eq!(source.checks.load(Ordering::Relaxed), 17);
    let mut archive = zip::ZipArchive::new(Cursor::new(prepared.artifact)).unwrap();
    assert_eq!(archive.len(), 5);
    assert_eq!(unzip(&mut archive, "project/data.bin"), BINARY);
    assert!(archive.by_name("project/empty/").unwrap().is_dir());
    let worktree = selection.roots()[1].archive_prefix();
    assert!(archive.by_name(&worktree).unwrap().is_dir());
    let manifest = unzip(&mut archive, "manifest.json");
    assert!(manifest.ends_with(b"\n"));
    assert_eq!(
        unzip(&mut archive, "manifest.sha256"),
        format!("{}  manifest.json\n", sha256(&manifest)).as_bytes()
    );
    let document: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
    assert_eq!(document["export_id"], prepared.export_id);
    assert_eq!(document["consistency"], "verified_copy");
    assert_eq!(document["coverage"]["atomic_snapshot"], false);
    assert_eq!(
        document["totals"],
        serde_json::json!({"files": 1, "directories": 2, "size_bytes": 4})
    );
    assert_eq!(document["files"][0]["sha256"], sha256(BINARY));
    assert_eq!(document["exclusions"][1]["count"], serde_json::Value::Null);
    let text = String::from_utf8(manifest).unwrap();
    for private in [
        ".env.fixture",
        ".codex",
        "/home/cma",
        "sandbox-uid",
        "pvc-uid",
    ] {
        assert!(!text.contains(private));
    }
}

#[tokio::test]
async fn discards_archive_after_inventory_bytes_or_authority_change() {
    let selection = test_selection().await;
    for source in [
        Source {
            changed_bytes: true,
            ..Source::default()
        },
        Source {
            changed_inventory: true,
            ..Source::default()
        },
    ] {
        assert!(matches!(
            prepare_archive(&selection, &source, ZipFixture::new(None), deadline()).await,
            Err(ArchivePrepareError::Source(ArchiveSourceError::Changed))
        ));
    }
    let source = Source::default();
    let assembler = ZipFixture::new(Some(&source.revoked));
    assert!(matches!(
        prepare_archive(&selection, &source, assembler, deadline()).await,
        Err(ArchivePrepareError::Source(
            ArchiveSourceError::OwnerSessionRequired
        ))
    ));
}

#[tokio::test]
async fn rejects_escaped_colliding_and_expired_requests_before_file_reads() {
    let selection = test_selection().await;
    for (path, expected) in [
        ("../sibling", ArchivePolicyError::UnsafePath),
        ("data.BIN", ArchivePolicyError::Collision),
        ("CoM¹.txt", ArchivePolicyError::UnsafePath),
    ] {
        let source = Source {
            unsafe_path: Some(path),
            ..Source::default()
        };
        let result = prepare_archive(&selection, &source, ZipFixture::new(None), deadline()).await;
        assert!(matches!(result, Err(ArchivePrepareError::Policy(error)) if error == expected));
        assert_eq!(source.reads.load(Ordering::Relaxed), 0);
    }
    let source = Source::default();
    assert!(matches!(
        prepare_archive(&selection, &source, ZipFixture::new(None), Instant::now()).await,
        Err(ArchivePrepareError::Deadline)
    ));
    assert_eq!(source.checks.load(Ordering::Relaxed), 0);
}
