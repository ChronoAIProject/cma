use super::*;
use sha2::{Digest, Sha256};
use std::{fs, io::ErrorKind};

#[test]
fn registry_covers_every_required_row_and_variant() {
    assert_eq!(
        catalog::ROWS.map(|row| row.id),
        [
            "8.1-1A", "8.1-1B", "8.1-2", "8.1-3", "8.1-4", "8.1-5", "8.1-6", "8.1-7", "8.1-8",
            "8.1-9", "8.2-1", "8.2-2", "8.2-3", "8.2-4", "8.3-1", "8.3-2", "8.3-3", "8.3-4",
            "8.3-5",
        ]
    );
    assert!(catalog::ROWS.iter().all(|row| row.valid()));
    let expected_variants = [5, 4, 8, 5, 4, 9, 4, 6, 7, 11, 2, 1, 1, 1, 2, 2, 3, 2, 1];
    assert_eq!(
        catalog::ROWS.map(|row| row.variants.len()),
        expected_variants
    );
    assert_eq!(
        catalog::ROWS
            .iter()
            .map(|row| row.replay_operations.len())
            .sum::<usize>(),
        20
    );
    assert_eq!(row("8.1-1A").unwrap().minimum_cases(), 213);
    let workspace = row("8.1-2").unwrap();
    let paused = workspace
        .variants
        .iter()
        .find(|variant| variant.name == "workspace_delete_paused")
        .unwrap();
    assert_eq!(paused.measurements[0].p95_max_ns, Some(80_000_000));
    assert_eq!(paused.measurements[0].max_ns, None);
    let stream = row("8.3-5").unwrap();
    assert_eq!(stream.variants[0].measurements.len(), 10);
    assert!(stream.variants[0].measurements[..5]
        .iter()
        .all(|rule| rule.max_ns == Some(300_000_000)));
}

fn frozen_inputs(root: &Path) -> String {
    let mut index = String::new();
    for path in [
        "manifest.json",
        "samples.jsonl",
        "faults.jsonl",
        "reconcile.jsonl",
    ] {
        let bytes = format!("synthetic {path}\n");
        fs::write(root.join(path), bytes.as_bytes()).unwrap();
        index.push_str(&format!("{:x}  {path}\n", Sha256::digest(bytes)));
    }
    fs::write(root.join("checksums.txt"), &index).unwrap();
    index
}

#[test]
fn diagnostic_cannot_authorize_full_gate() {
    let root = tempfile::tempdir().unwrap();
    let lane = root.path().join("lane.json");
    fs::write(&lane, b"{}").unwrap();
    assert!(plan(&lane, Scope::Row(row("8.1-4").unwrap()), root.path()).is_err());
    frozen_inputs(root.path());
    assert_eq!(checksums::verify(root.path()), Ok(()));
    assert!(verify(root.path()).is_err());
    assert!(!root.path().join("summary.json").exists());
}

#[test]
fn checksum_verification_rejects_mutation_and_preserves_missing_input() {
    let root = tempfile::tempdir().unwrap();
    let index = frozen_inputs(root.path());
    fs::remove_file(root.path().join("faults.jsonl")).unwrap();
    assert_eq!(
        checksums::verify(root.path()),
        Err(checksums::Error::Io(ErrorKind::NotFound))
    );
    fs::write(root.path().join("samples.jsonl"), b"changed").unwrap();
    assert_eq!(
        checksums::verify(root.path()),
        Err(checksums::Error::DigestMismatch)
    );
    for name in [
        "../other.json",
        "/absolute.json",
        "file//repeat",
        "manifest.json",
    ] {
        fs::write(
            root.path().join("checksums.txt"),
            format!("{index}{}  {name}\n", "0".repeat(64)),
        )
        .unwrap();
        assert_eq!(
            checksums::verify(root.path()),
            Err(checksums::Error::Malformed)
        );
    }
}
