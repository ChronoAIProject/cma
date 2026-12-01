use super::fixture;
use crate::alv2::{
    evidence::{self, Error, EvidenceBundle},
    types::Execution,
};
use std::fs;

#[test]
fn f30_duplicate_field_and_truncated_record_report_the_exact_line() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let manifest = fixture::manifest();
    let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    fs::write(root.join("manifest.json"), &manifest_bytes).unwrap();
    for name in ["faults.jsonl", "reconcile.jsonl"] {
        fs::write(root.join(name), b"").unwrap();
    }
    let sample = evidence::sample_for_case(
        &manifest,
        &evidence::digest(&manifest_bytes),
        &manifest.cases[0],
        fixture::id("sample"),
        &fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(100), 1),
        Execution::Completed,
        fixture::id("observed"),
    )
    .unwrap();
    let valid = serde_json::to_string(&sample).unwrap();
    let duplicate = format!(
        "{{\"execution\":\"completed\",{}",
        valid.strip_prefix('{').unwrap()
    );
    let truncated = valid.strip_suffix('}').unwrap();
    for damaged in [duplicate.as_str(), truncated] {
        fs::write(root.join("samples.jsonl"), format!("{valid}\n{damaged}\n")).unwrap();
        super::super::checksums::write(root).unwrap();
        super::super::checksums::verify(root).unwrap();
        assert!(matches!(
            EvidenceBundle::read(root),
            Err(Error::JsonLine {
                file: "samples.jsonl",
                line: 2,
                ..
            })
        ));
    }
}
