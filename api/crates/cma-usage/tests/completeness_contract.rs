use cma_usage::completeness_contract::{Coverage, Statement};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::PathBuf};

const MANIFEST_SHA256: &str = "d7bbfa8fda130be34acdc19c39ac0cba60a0a50a38a149bbf3e2c28c0248780d";

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cma_minute_completeness_v1")
}

#[test]
fn completeness_statement_manifest_and_contract() {
    let base = root();
    let manifest_bytes = fs::read(base.join("manifest.json")).unwrap();
    assert_eq!(sha(&manifest_bytes), MANIFEST_SHA256);
    let manifest: Value = serde_json::from_slice(&manifest_bytes).unwrap();
    let mut hashes = BTreeMap::new();
    for item in manifest["fixtures"].as_array().unwrap() {
        let filename = item["file"].as_str().unwrap();
        let bytes = fs::read(base.join(filename)).unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(serde_json_canonicalizer::to_vec(&value).unwrap(), bytes);
        assert_eq!(sha(&bytes), item["sha256"]);
        assert_eq!(
            Statement::from_value(value).is_ok(),
            item["valid"].as_bool().unwrap(),
            "{filename}"
        );
        hashes.insert(filename, sha(&bytes));
    }
    assert_eq!(
        sha(&serde_json_canonicalizer::to_vec(&hashes).unwrap()),
        manifest["bundle_sha256"]
    );
}

#[test]
fn observed_zero_and_missing_are_distinct_contributors() {
    let bytes = fs::read(root().join("measured-missing-zero.canonical.json")).unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let statement = Statement::from_value(value).unwrap();
    assert_eq!(statement.facts.len(), 1);
    assert_eq!(statement.contributions.len(), 3);
    assert!(statement
        .contributions
        .iter()
        .any(|c| c.coverage == Coverage::Missing));
    assert!(statement
        .contributions
        .iter()
        .any(|c| c.coverage == Coverage::ObservedZero));
}

fn wire_statement() -> Value {
    serde_json::from_slice(&fs::read(root().join("full-minute.canonical.json")).unwrap()).unwrap()
}

#[test]
fn completeness_wire_shape_and_refusal_order() {
    let mut value = wire_statement();
    let statement = Statement::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(&statement).unwrap(), value);
    value["unexpected"] = true.into();
    assert_eq!(Statement::from_value(value), Err("invalid_statement"));

    let mut value = wire_statement();
    value["revision"] = "01".into();
    assert_eq!(Statement::from_value(value), Err("invalid_statement"));

    let mut value = wire_statement();
    value.as_object_mut().unwrap().remove("producer_hold");
    value["schema_version"] = 2.into();
    assert_eq!(
        Statement::from_value(value.clone()),
        Err("noncanonical_statement_shape")
    );

    value["producer_hold"] = Value::Null;
    value["revision"] = "2".into();
    assert_eq!(
        Statement::from_value(value.clone()),
        Err("invalid_statement_identity")
    );
    value["schema_version"] = 1.into();
    assert_eq!(
        Statement::from_value(value.clone()),
        Err("invalid_statement_predecessor")
    );
    value["revision"] = "1".into();
    value["start_boundary"] = "retirement".into();
    value["projected_revision"] = "1".into();
    assert_eq!(
        Statement::from_value(value.clone()),
        Err("invalid_scope_boundary")
    );
    value["start_boundary"] = "minute".into();
    value["producer_hold"] = "BAD".into();
    assert_eq!(
        Statement::from_value(value.clone()),
        Err("incomplete_capture_projection")
    );
    value["projected_revision"] = "42".into();
    value["positions"][0]["sequence"] = "0".into();
    assert_eq!(
        Statement::from_value(value.clone()),
        Err("invalid_producer_hold")
    );
    value["producer_hold"] = Value::Null;
    assert_eq!(
        Statement::from_value(value),
        Err("invalid_stream_positions")
    );
}

#[test]
fn completeness_statement_text_and_collection_refusals() {
    for name in ["\u{2003}owner", "owner\u{a0}", "own\u{0081}er"] {
        let mut value = wire_statement();
        value["owner"]["subject"] = name.into();
        assert_eq!(
            Statement::from_value(value),
            Err("invalid_statement_identity")
        );
    }
    let mut value = wire_statement();
    value["owner"]["subject"] = "own\u{2003}er".into();
    assert!(Statement::from_value(value.clone()).is_ok());

    let mut value = wire_statement();
    let fact = value["facts"][0].clone();
    value["facts"].as_array_mut().unwrap().push(fact);
    value["timeline"][0]["interval"]["end_ms"] = "1795132859999".into();
    assert_eq!(Statement::from_value(value.clone()), Err("lifecycle_gap"));
    value["timeline"][0]["interval"]["end_ms"] = "1795132860000".into();
    assert_eq!(Statement::from_value(value), Err("noncanonical_fact_set"));

    let mut value = wire_statement();
    value["contributions"][0]["facts"][0] = "00000000-0000-4000-8000-000000000065".into();
    assert_eq!(
        Statement::from_value(value.clone()),
        Err("unknown_fact_reference")
    );
    value["contributions"][0]["resource"]["id"] = "other".into();
    assert_eq!(
        Statement::from_value(value),
        Err("unexpected_or_duplicate_contribution")
    );
}

#[test]
fn completeness_indexes_keep_row_order_and_interval_boundaries() {
    let baseline = Statement::from_value(wire_statement()).unwrap();
    let mut statement = baseline.clone();
    statement.timeline.clear();
    assert_eq!(statement.validate(), Err("invalid_timeline_bound"));

    let mut statement = baseline.clone();
    statement.timeline[0].source_revision.0 = 0;
    assert_eq!(statement.validate(), Err("invalid_lifecycle_timeline"));

    let mut statement = baseline.clone();
    statement.facts.resize(257, statement.facts[0].clone());
    assert_eq!(statement.validate(), Err("statement_item_bound"));

    let mut statement = baseline.clone();
    statement.facts[0].evidence_revision.0 = 0;
    statement.contributions[0].facts.clear();
    assert_eq!(statement.validate(), Err("invalid_fact_reference"));
    statement.facts[0].evidence_revision.0 = 1;
    assert_eq!(statement.validate(), Err("coverage_without_fact"));

    let mut statement = baseline.clone();
    statement.contributions[0].binding_revisions = vec![
        cma_usage::completeness_contract::Number(2),
        cma_usage::completeness_contract::Number(2),
    ];
    statement.contributions[0].facts.clear();
    assert_eq!(statement.validate(), Err("invalid_contribution"));

    let mut statement = baseline.clone();
    let mut second = statement.facts[0].clone();
    second.fact_id = "00000000-0000-4000-8000-000000000065".into();
    statement.facts.push(second.clone());
    statement.contributions[0].facts.push(second.fact_id);
    assert_eq!(statement.validate(), Ok(()));
    statement.contributions[0].facts[1] = "00000000-0000-4000-8000-000000000066".into();
    assert_eq!(statement.validate(), Err("unknown_fact_reference"));
    statement.contributions[0].facts.clear();
    statement.contributions[0]
        .facts
        .push("00000000-0000-4000-8000-000000000063".into());
    assert_eq!(statement.validate(), Err("unknown_fact_reference"));

    let mut statement = baseline;
    statement.contributions.pop();
    assert_eq!(statement.validate(), Err("incomplete_contributor_set"));
}

#[test]
fn completeness_measured_residuals_allow_adjacency_and_refuse_overlap() {
    use cma_usage::completeness_contract::{ContributionKind, Number};

    let bytes = fs::read(root().join("measured-missing-zero.canonical.json")).unwrap();
    let mut statement = Statement::from_value(serde_json::from_slice(&bytes).unwrap()).unwrap();
    let mut first = statement.contributions[0].clone();
    first.kind = ContributionKind::Residual;
    first.resource.id = "residual-resource".into();
    first.facts = vec![statement.facts[0].fact_id.clone()];
    first.interval.start_ms = statement.scope.start_ms;
    first.interval.end_ms = Number(statement.scope.start_ms.0 + 1);
    let mut adjacent = first.clone();
    adjacent.interval.start_ms = first.interval.end_ms;
    adjacent.interval.end_ms = Number(first.interval.end_ms.0 + 1);
    statement.contributions.push(first);
    statement.contributions.push(adjacent);
    assert_eq!(statement.validate(), Ok(()));

    let last = statement.contributions.last_mut().unwrap();
    last.interval.start_ms.0 -= 1;
    assert_eq!(statement.validate(), Err("overlapping_contributions"));
    let last = statement.contributions.last_mut().unwrap();
    last.facts[0] = "00000000-0000-4000-8000-000000000000".into();
    assert_eq!(statement.validate(), Err("unknown_fact_reference"));
}

#[test]
fn completeness_accepts_last_contribution_slot_and_refuses_the_next() {
    use cma_usage::completeness_contract::{ContributionKind, Number};

    let bytes = fs::read(root().join("measured-missing-zero.canonical.json")).unwrap();
    let mut statement = Statement::from_value(serde_json::from_slice(&bytes).unwrap()).unwrap();
    let mut residual = statement.contributions[0].clone();
    residual.kind = ContributionKind::Residual;
    residual.facts = vec![statement.facts[0].fact_id.clone()];
    residual.resource.id = "residual-resource".into();
    while statement.contributions.len() < 768 {
        let start = statement.scope.start_ms.0 + statement.contributions.len() as u64;
        residual.interval.start_ms = Number(start);
        residual.interval.end_ms = Number(start + 1);
        statement.contributions.push(residual.clone());
    }
    assert_eq!(statement.contributions.len(), 768);
    assert_eq!(statement.validate(), Ok(()));
    statement.contributions.push(residual);
    assert_eq!(statement.validate(), Err("statement_item_bound"));
}
