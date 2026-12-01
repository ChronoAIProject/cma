use super::{fixture, planned_matrix};
use crate::alv2::{
    evidence::{digest, source::ClockCalibration},
    gate::{case_report, coverage},
    sandbox::{pause_inventory_fixture, PauseInventoryMutation},
    types::{CaseClass, Row, Source, Verdict},
};
use std::fs;

#[test]
fn f49_pause_keeps_the_original_bound_home_and_excludes_the_unrelated_spare() {
    assert_pause_inventory(PauseInventoryMutation::None, Verdict::Pass, None);
}

#[test]
fn f50_pause_rejects_original_compute_residue_or_a_replacement_home() {
    for (mutation, reason) in [
        (
            PauseInventoryMutation::ResidualOriginalPod,
            "pause_original_compute_absent",
        ),
        (PauseInventoryMutation::ReplacedPvc, "original_pvc_retained"),
    ] {
        assert_pause_inventory(mutation, Verdict::Fail, Some(reason));
    }
}

fn assert_pause_inventory(
    mutation: PauseInventoryMutation,
    expected: Verdict,
    reason: Option<&str>,
) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("artifacts")).unwrap();
    let mut bundle = planned_matrix(&coverage::registered_cases(), Some(Row::Row816));
    let manifest = &mut bundle.manifest;
    for (name, source) in [
        ("runner", Source::Runner),
        ("mongo", Source::MongoMajority),
        ("runtime", Source::Runtime),
        ("operator", Source::K8sOperator),
        ("nyxid", Source::NyxidAudit),
        ("gateway", Source::CmaegAudit),
    ] {
        let mut clock = fixture::clock(name, source);
        let locator = clock.calibration_ref.locator.clone().unwrap();
        let calibration = ClockCalibration::for_clock(manifest, &clock, locator);
        let bytes = serde_json::to_vec(&calibration).unwrap();
        fs::write(root.join(&clock.calibration_ref.path), &bytes).unwrap();
        clock.calibration_ref.sha256 = digest(&bytes);
        manifest.clocks.retain(|existing| existing.source != source);
        manifest.clocks.push(clock);
    }
    let manifest_sha256 = digest(&serde_json::to_vec(manifest).unwrap());
    let case = manifest
        .cases
        .iter()
        .find(|case| {
            case.class == CaseClass::Fault && case.variant.as_str() == "pause_three_active"
        })
        .unwrap();
    let result = pause_inventory_fixture(
        root,
        manifest,
        &manifest_sha256,
        case,
        fixture::id("pause-inventory"),
        mutation,
    );
    let mut checks = Vec::new();
    assert_eq!(
        case_report::assess(root, manifest, case, &result, &mut checks),
        expected,
        "{checks:?}"
    );
    if let Some(reason) = reason {
        assert!(checks.iter().any(|check| {
            check.verdict == Verdict::Fail && check.reason_code.as_str() == reason
        }));
    }
}
