use super::{fixture, materialize_clocks, planned_matrix};
use crate::alv2::{
    evidence::digest,
    gate::{case_report, coverage},
    types::{CaseClass, Row, Source, Verdict},
    workspace_agent::{agent_authority_fixture, AuthorityMutation},
};

#[test]
fn f47_stop_quiesces_the_process_and_preserves_home_and_conversation() {
    assert_agent_authority("stop_background_activity", AuthorityMutation::None, None);
}

#[test]
fn f48_stop_rejects_a_remaining_process_or_a_growing_marker() {
    assert_agent_authority(
        "stop_background_activity",
        AuthorityMutation::LivePid,
        Some("runtime_process_zero_after_stop"),
    );
    assert_agent_authority(
        "stop_background_activity",
        AuthorityMutation::MarkerGrowth,
        Some("writer_stays_quiescent"),
    );
}

#[test]
fn f53_delete_unbinds_the_signed_target_and_preserves_the_shared_connection() {
    assert_agent_authority("delete_bound_agent", AuthorityMutation::None, None);
}

#[test]
fn f54_delete_rejects_a_retained_target_or_an_unrelated_unbind() {
    for mutation in [
        AuthorityMutation::RetainedOldRoute,
        AuthorityMutation::RemovedUnrelatedRoute,
    ] {
        assert_agent_authority(
            "delete_bound_agent",
            mutation,
            Some("gateway_followup_scope"),
        );
    }
}

fn assert_agent_authority(variant: &str, mutation: AuthorityMutation, reason: Option<&str>) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut bundle = planned_matrix(&coverage::registered_cases(), Some(Row::Row815));
    let manifest = &mut bundle.manifest;
    materialize_clocks(
        root,
        manifest,
        &[
            ("runner", Source::Runner),
            ("operator", Source::Operator),
            ("mongo", Source::MongoMajority),
            ("runtime", Source::Runtime),
            ("k8s", Source::K8sOperator),
            ("nyxid", Source::NyxidAudit),
            ("gateway", Source::CmaegAudit),
        ],
    );
    let manifest_sha256 = digest(&serde_json::to_vec(manifest).unwrap());
    let case = manifest
        .cases
        .iter()
        .find(|case| case.class == CaseClass::Fault && case.variant.as_str() == variant)
        .unwrap();
    let result = agent_authority_fixture(
        root,
        manifest,
        &manifest_sha256,
        case,
        fixture::id(variant),
        mutation,
    );
    let mut checks = Vec::new();
    let expected = reason.map_or(Verdict::Pass, |_| Verdict::Fail);
    assert_eq!(
        case_report::assess(root, manifest, case, &result, &mut checks),
        expected,
        "{variant} {mutation:?}: {checks:?}"
    );
    let nonpassing: Vec<_> = checks
        .iter()
        .filter(|check| check.verdict != Verdict::Pass)
        .map(|check| (check.verdict, check.reason_code.as_str()))
        .collect();
    assert_eq!(
        nonpassing,
        reason
            .into_iter()
            .map(|reason| (Verdict::Fail, reason))
            .collect::<Vec<_>>(),
        "{variant} {mutation:?}"
    );
}
