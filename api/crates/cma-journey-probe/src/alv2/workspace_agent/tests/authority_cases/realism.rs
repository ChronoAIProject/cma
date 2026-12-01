use super::*;
use crate::alv2::evidence::{EvidenceBundle, EvidenceSink};

#[test]
fn realism_requires_nonempty_live_output_from_the_same_operation() {
    let mut d = realism_fixture();
    d.pass();
    let mut expected = live_manifest(&d);
    assert!(assess_manifest(&expected, &d.plan, &d.data).is_empty());
    expected.fixtures[0].provider_ref = Some(id("other-provider"));
    assert_eq!(
        assess_manifest(&expected, &d.plan, &d.data),
        [Rejection::Contradicted("authorized_live_model_fixture")]
    );
    d.inventory(
        "conversation",
        R,
        Followup,
        &[("live_model_output_bytes", int(0))],
    );
    d.reject(Rejection::Contradicted("live_model_output"));
}

fn live_manifest(d: &Diagnostic) -> Manifest {
    let mut expected = manifest();
    expected.clocks = d.clocks.clone();
    expected.cases = vec![d.plan.clone()];
    expected.fixtures[0].model_mode = ModelMode::Live;
    expected.fixtures[0].provider_ref = Some(id("authorized-provider"));
    expected
}

fn realism_fixture() -> Diagnostic {
    let mut d = Diagnostic::new("turn_admit", CaseClass::Realism, "turn", "command");
    d.subject(
        AffectedOperation,
        "conversation",
        "session",
        "command",
        Some("primary"),
    );
    d.fact("command_effect_count", int(1));
    d.runner("dispatch", "command", 1_000_000);
    d.runner("durable_admitted", "command", 11_000_000);
    d.measure("e2e", "dispatch", "durable_admitted");
    let admission = digest(b"turn admission receipt");
    d.event_fact(
        "admission_receipt_sha256",
        "durable_admitted",
        opaque(admission.as_str()),
    );
    d.inventory("primary", M, Before, &[("command_ids", set(&[]))]);
    d.inventory(
        "primary",
        M,
        Settled,
        &[
            ("turn_identity", set(&["command", "turn", "session"])),
            ("command_ids", set(&["command"])),
            ("admission_receipt", set(&["command", "turn"])),
            ("admission_receipt_sha256", opaque(admission.as_str())),
        ],
    );
    let lineage = set(&["command", "session", "command"]);
    let output = opaque(digest(b"synthetic output").as_str());
    d.inventory(
        "conversation",
        M,
        Followup,
        &[
            ("live_conversation_completed", lineage.clone()),
            ("live_model_output_sha256", output.clone()),
        ],
    );
    d.inventory(
        "conversation",
        R,
        Followup,
        &[
            ("live_conversation_completed", lineage),
            ("live_model_output_sha256", output),
            ("live_model_output_bytes", int(16)),
            ("live_model_mode", opaque("live")),
            ("live_model_provider_ref", opaque("authorized-provider")),
        ],
    );
    d.inventory_event("live_conversation_completed", "conversation", M, Followup);
    d
}

#[test]
fn multi_subject_realism_passes_the_source_reader_and_row_assessment() {
    let diagnostic = realism_fixture();
    let mut manifest = live_manifest(&diagnostic);
    let directory = tempfile::tempdir().unwrap();
    let sources = directory.path().join("sources");
    let root = directory.path().join("bundle");
    super::bundle::populate_manifest(&sources, &mut manifest);
    let sink = EvidenceSink::create(&root, &manifest).unwrap();
    sink.import_manifest_artifacts(&sources).unwrap();
    let plan = &manifest.cases[0];
    let result = super::bundle::materialize(
        &sources,
        &manifest,
        sink.manifest_sha256(),
        plan,
        id("realism"),
        diagnostic.data,
    );
    sink.import_case_artifacts(&sources, &result).unwrap();
    sink.append(&result).unwrap();
    sink.finish().unwrap();
    let bundle = EvidenceBundle::read(&root).unwrap();
    let imported = bundle.case_result(&plan.case_id).unwrap();
    assert_eq!(imported.sample.subjects.len(), 2);
    let sample_event = &imported.sample.events["live_conversation_completed"];
    let subject_event =
        &imported.sample.subject_observations[0].events["live_conversation_completed"];
    assert_ne!(
        sample_event.witness.artifact,
        subject_event.witness.artifact
    );
    assert!(assess_manifest(&bundle.manifest, &bundle.manifest.cases[0], &imported).is_empty());
}
