use cma_ops::catalog_export_command_rules::*;

#[test]
fn catalog_arguments_distinguish_routing_from_admission() {
    let exact = ["--home-backup-catalog-export".into(), "output".into()];
    assert!(catalog_route(&exact));
    assert_eq!(catalog_invocation(&exact), Ok("output"));
    for arguments in [
        vec![],
        vec!["--home-backup-catalog-export".into()],
        vec!["--home-backup-catalog-export-extra".into(), "output".into()],
        vec!["command".into(), "--home-backup-catalog-export".into()],
    ] {
        assert_eq!(catalog_invocation(&arguments), Err("catalog_export_usage"));
    }
    assert!(catalog_route(&[
        "first".into(),
        "--home-backup-catalog-export-extra".into()
    ]));
    assert!(!catalog_route(&["--home-backup-catalog-expor".into()]));
    assert!(!catalog_route(&["--home-backup-catalog-exporé".into()]));
}

#[test]
fn catalog_identity_checks_both_raw_fixed_width_fields() {
    let source = [b'a'; 40];
    let executable = [b'9'; 64];
    assert!(catalog_hex(b"1af9", 4));
    assert!(!catalog_hex(b"1Af9", 4));
    assert_eq!(catalog_identity(&source, &executable), Ok(()));
    for (source, executable) in [
        (&source[..39], executable.as_slice()),
        (source.as_slice(), &executable[..63]),
        (&[b'A'; 40], executable.as_slice()),
        (source.as_slice(), &[b'g'; 64]),
    ] {
        assert_eq!(
            catalog_identity(source, executable),
            Err("catalog_export_identity_required")
        );
    }
}

#[test]
fn catalog_size_and_timeout_keep_the_original_limits() {
    assert_eq!(catalog_executable_step(536_870_912, 0), Ok(None));
    assert_eq!(
        catalog_executable_step(536_870_911, 1),
        Ok(Some(536_870_912))
    );
    for (total, count) in [(536_870_912, 1), (u64::MAX, 1)] {
        assert_eq!(
            catalog_executable_step(total, count),
            Err("catalog_export_executable_unavailable")
        );
    }
    assert_eq!(catalog_artifact_size(16_777_216), Ok(()));
    assert_eq!(
        catalog_artifact_size(16_777_217),
        Err("catalog_export_output_invalid")
    );
    let settings = catalog_command_effects();
    assert_eq!(
        (
            settings.timeout_seconds,
            settings.selection_seconds,
            settings.connect_seconds
        ),
        (75, 5, 5)
    );
    assert_eq!(
        (settings.retry_reads, settings.retry_writes),
        (false, false)
    );
    assert_eq!(settings.app_name, "cma-home-backup-catalog-export");
    assert_eq!(settings.readback_bytes, 16_777_217);
}

#[test]
fn catalog_destination_and_retained_inode_are_checked() {
    assert_eq!(catalog_destination(true, true), Ok(()));
    for (canonical, absent) in [(false, true), (true, false), (false, false)] {
        assert_eq!(
            catalog_destination(canonical, absent),
            Err("catalog_export_private_new_file_required")
        );
    }
    let inode = (7, 8);
    assert_eq!(catalog_file(true, 0o100600, 1, inode, inode), Ok(()));
    for (regular, mode, links, opened) in [
        (false, 0o600, 1, inode),
        (true, 0o640, 1, inode),
        (true, 0o600, 2, inode),
        (true, 0o600, 1, (7, 9)),
        (true, 0o600, 1, (6, 8)),
    ] {
        assert_eq!(
            catalog_file(regular, mode, links, inode, opened),
            Err("catalog_export_publication_failed")
        );
    }
}

#[test]
fn catalog_payload_and_readback_bind_exact_original_bytes() {
    assert_eq!(catalog_payload_digest(Some("exact"), "exact"), Ok(()));
    for claimed in [None, Some("EXACT"), Some("wrong")] {
        assert_eq!(
            catalog_payload_digest(claimed, "exact"),
            Err("catalog_export_output_invalid")
        );
    }
    assert_eq!(catalog_readback(b"abc", b"abc"), Ok(()));
    for retained in [b"abd".as_slice(), b"abcd", b"ab"] {
        assert_eq!(
            catalog_readback(retained, b"abc"),
            Err("catalog_export_publication_failed")
        );
    }
}

#[test]
fn catalog_receipt_keeps_original_field_values() {
    let receipt = catalog_publication_receipt(1, 2, 3, 4, 5, 6);
    assert_eq!(receipt.format, ("format", "home-backup-catalog-receipt-v1"));
    assert_eq!(
        receipt.fields,
        [
            ("artifact_sha256", 1),
            ("payload_sha256", 2),
            ("run_sha256", 3),
            ("source_revision_claim", 4),
            ("executable_sha256", 5),
            ("counts", 6),
        ]
    );
}

#[test]
fn catalog_publication_preserves_refusals_and_reads_back_private_bytes() {
    use cma_ops::catalog_export_command::{publish, CatalogExportBackend, Result};
    use mongodb::{options::ClientOptions, Client, Database};
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::fs::{self, DirBuilder, OpenOptions};
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    struct Files;
    #[async_trait::async_trait]
    impl CatalogExportBackend for Files {
        fn bind_client(&self, _: &mut ClientOptions, _: &str) {
            panic!("local publication must not connect to MongoDB");
        }

        fn require_private_parent(&self, path: &Path) -> Result<()> {
            let parent = path.parent().ok_or("no parent")?;
            let metadata = fs::symlink_metadata(parent).map_err(|_| "no parent metadata")?;
            if path.is_absolute() && metadata.is_dir() && metadata.mode() & 0o777 == 0o700 {
                Ok(())
            } else {
                Err("invalid parent")
            }
        }

        fn publish_private(&self, path: &Path, bytes: &[u8]) -> Result<()> {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .and_then(|mut file| file.write_all(bytes))
                .map_err(|_| "write failed")
        }

        async fn observe(&self, _: &Client, _: &Database, _: String, _: String) -> Result<Vec<u8>> {
            panic!("local publication must not read MongoDB");
        }
    }

    let temp = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(uuid::Uuid::new_v4().to_string());
    DirBuilder::new().mode(0o700).create(&temp).unwrap();
    let directory = TempDir(temp);
    let output = directory.0.join("catalog.json");
    let payload_json = json!({
        "run_id": "example-run",
        "identity": {"source_revision_claim": "revision", "executable_sha256": "binary"},
        "collections": {
            "sandboxes": {"count": 1},
            "home_backup_schedules": {"count": 2},
            "home_backups": {"count": 3},
        },
    })
    .to_string();
    let payload_sha256 = format!("{:x}", Sha256::digest(payload_json.as_bytes()));
    let wrong = json!({"payload_json": &payload_json, "payload_sha256": "other"}).to_string();
    assert_eq!(
        publish(&Files, &output, wrong.as_bytes()),
        Err("catalog_export_output_invalid")
    );
    assert!(!output.exists());
    let bytes =
        json!({"payload_json": &payload_json, "payload_sha256": &payload_sha256}).to_string();
    let receipt = publish(&Files, &output, bytes.as_bytes()).unwrap();
    let received: Value = serde_json::from_str(&receipt).unwrap();
    assert_eq!(
        received,
        json!({
            "format": "home-backup-catalog-receipt-v1",
            "artifact_sha256": format!("{:x}", Sha256::digest(bytes.as_bytes())),
            "payload_sha256": payload_sha256,
            "run_sha256": format!("{:x}", Sha256::digest(b"example-run")),
            "source_revision_claim": "revision",
            "executable_sha256": "binary",
            "counts": {"sandboxes": 1, "home_backup_schedules": 2, "home_backups": 3},
        })
    );
    assert_eq!(fs::read(&output).unwrap(), bytes.as_bytes());
    assert_eq!(fs::metadata(&output).unwrap().mode() & 0o777, 0o600);
    assert_eq!(
        publish(&Files, &output, bytes.as_bytes()),
        Err("catalog_export_private_new_file_required")
    );
}
