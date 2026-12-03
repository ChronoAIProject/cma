//! Retirement bundles imported through the gate's case reader.

use super::{
    definitions,
    import_fixture::{ids, int, val, yes, Bundle, MILLI, SECOND},
    validate_imported_retirement, Finding,
};
use crate::alv2::types::{CaseClass, Domain, FaultKind, Source, Stage, SubjectRole};

fn assess(bundle: Bundle<'_>) -> Vec<Finding> {
    let root = bundle.root;
    let variant = bundle.sample.variant.clone();
    let class = bundle.sample.class;
    let (manifest, result) = bundle.finish();
    let case = definitions()
        .iter()
        .find(|case| case.variant == variant.as_str() && case.class == class)
        .unwrap();
    validate_imported_retirement(case, &manifest, &result, root)
}

/// An Active Sandbox retired with every external group settled before Retired.
fn retire<'r>(
    root: &'r std::path::Path,
    variant: &str,
    class: CaseClass,
    retained_pvc: bool,
) -> Bundle<'r> {
    let mut bundle = Bundle::new(root, variant, class);
    bundle.subject("sandbox", SubjectRole::Primary, Some("retire-operation"));
    for (child, key, state) in [
        ("workspace-1", "workspace_state", "removed"),
        ("worktree-1", "worktree_state", "removed"),
        ("agent-1", "agent_state", "deleted"),
    ] {
        bundle.subject(child, SubjectRole::Child, None);
        bundle.set(child, Domain::M, &[Stage::Terminal], &[(key, val(state))]);
    }
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Before],
        &[
            ("sandbox_state", val("active")),
            ("workspace_ids", ids(&["workspace-1"])),
            ("worktree_ids", ids(&["worktree-1"])),
            ("agent_ids", ids(&["agent-1"])),
        ],
    );
    let debts = ids(&["debt-credential", "debt-channel", "debt-home"]);
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Terminal],
        &[
            ("sandbox_state", val("retiring")),
            ("owner_slot_released", yes(true)),
            ("unfinished_command_ids", ids(&[])),
            ("enabled_trigger_ids", ids(&[])),
            ("expected_debt_ids", debts.clone()),
            ("unsettled_debt_ids", debts),
        ],
    );
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Settled],
        &[
            ("sandbox_state", val("retired")),
            ("unsettled_debt_ids", ids(&[])),
            ("dead_letter_ids", ids(&[])),
        ],
    );
    bundle.set(
        "sandbox",
        Domain::N,
        &[Stage::Before],
        &[("original_issuance_ref", val("issuance-1"))],
    );
    bundle.set(
        "sandbox",
        Domain::N,
        &[Stage::Settled],
        &[
            ("original_issuance_ref", val("issuance-1")),
            ("retirement_disposition", val("Revoked")),
            ("retirement_receipt_ids", ids(&["revocation-1"])),
            ("active_key_ids", ids(&[])),
        ],
    );
    bundle.set(
        "sandbox",
        Domain::G,
        &[Stage::Before],
        &[("active_binding_ids", ids(&["binding-1"]))],
    );
    bundle.set(
        "sandbox",
        Domain::G,
        &[Stage::Settled],
        &[
            ("active_binding_ids", ids(&[])),
            ("unbind_receipt_ids", ids(&["unbind-1"])),
        ],
    );
    bundle.set(
        "sandbox",
        Domain::K,
        &[Stage::Before],
        &[("pvc_ref", val("home"))],
    );
    let pvcs: &[&str] = if retained_pvc { &["home"] } else { &[] };
    bundle.set(
        "sandbox",
        Domain::K,
        &[Stage::Settled],
        &[
            ("pod_ids", ids(&[])),
            ("claim_ids", ids(&[])),
            ("sandbox_crd_ids", ids(&[])),
            ("pvc_ids", ids(pvcs)),
        ],
    );
    bundle.fact(
        "runtime_rpc_before_seal_count",
        int(0),
        Source::MongoMajority,
    );
    for (name, source, at) in [
        ("dispatch", Source::Runner, MILLI),
        ("seal_commit", Source::MongoMajority, 5 * MILLI),
        ("api_return", Source::Runner, 20 * MILLI),
        ("pod_absence_confirmed", Source::K8sOperator, 3 * SECOND),
        ("pvc_release", Source::K8sOperator, 4 * SECOND),
        ("external_settled", Source::MongoMajority, 5 * SECOND),
        ("retired_commit", Source::MongoMajority, 6 * SECOND),
        ("terminal", Source::Runner, 7 * SECOND),
    ] {
        bundle.event(name, source, at);
    }
    bundle.measure("api", "dispatch", "api_return");
    bundle.measure("full", "dispatch", "terminal");
    let settled_groups = if retained_pvc { 2 } else { 3 };
    for (key, value) in [
        ("predecessor_state", val("active")),
        ("slot_released_in_seal", yes(true)),
        ("expected_external_debt_group_count", int(3)),
        ("settled_external_debt_group_count", int(settled_groups)),
        ("terminal_retired", yes(true)),
        ("owned_pod_count", int(0)),
        ("owned_pvc_count", int(pvcs.len() as i64)),
        ("active_key_count", int(0)),
        ("remaining_binding_count", int(0)),
    ] {
        bundle.fact(key, value, Source::Runner);
    }
    bundle
}

#[test]
fn imported_retirement_requires_every_external_group_before_retired() {
    let root = tempfile::tempdir().unwrap();
    for class in [CaseClass::Sla, CaseClass::Realism] {
        assert_eq!(
            assess(retire(root.path(), "retire_active", class, false)),
            vec![]
        );
    }
    assert_eq!(
        assess(retire(root.path(), "retire_active", CaseClass::Sla, true)),
        vec![Finding::Failed("retirement_exact_external_debts")]
    );

    let mut unsealed = retire(root.path(), "retire_active", CaseClass::Sla, false);
    unsealed.set(
        "sandbox",
        Domain::M,
        &[Stage::Terminal],
        &[("owner_slot_released", yes(false))],
    );
    unsealed.fact("slot_released_in_seal", yes(false), Source::Runner);
    assert_eq!(
        assess(unsealed),
        vec![Finding::Failed("retirement_atomic_local_seal")]
    );

    let mut unavailable = retire(root.path(), "retire_unavailable", CaseClass::Fault, false);
    unavailable.fault(FaultKind::RuntimeUnavailable, &["sandbox"]);
    assert_eq!(assess(unavailable), vec![]);
}

#[test]
fn imported_retirement_checks_same_owner_recreation_and_signed_ingress() {
    let root = tempfile::tempdir().unwrap();
    let recreate = |gap: u128| {
        let mut bundle = retire(
            root.path(),
            "retire_immediate_recreate",
            CaseClass::Fault,
            false,
        );
        bundle.fault(FaultKind::OtherApproved, &["sandbox"]);
        bundle.subject(
            "sandbox-2",
            SubjectRole::Replacement,
            Some("create-operation"),
        );
        bundle.set(
            "sandbox-2",
            Domain::M,
            &[Stage::Settled],
            &[("sandbox_state", val("provisioning"))],
        );
        bundle.set(
            "sandbox-2",
            Domain::M,
            &[Stage::Followup],
            &[("sandbox_state", val("active"))],
        );
        bundle.event("recreate_dispatch", Source::Runner, 20 * MILLI + gap);
        bundle.measure("recreate_gap", "api_return", "recreate_dispatch");
        bundle.fact("replacement_admitted", yes(true), Source::Runner);
        bundle
    };
    assert_eq!(assess(recreate(300 * MILLI)), vec![]);
    assert_eq!(
        assess(recreate(400 * MILLI)),
        vec![Finding::Failed("retirement_recreate_300ms")]
    );

    let ingress = |redelivered: bool| {
        let mut bundle = retire(root.path(), "retire_bound_sandbox", CaseClass::Fault, false);
        bundle.fault(FaultKind::ProviderFinalityObservation, &["sandbox"]);
        bundle.set(
            "sandbox",
            Domain::G,
            &[Stage::Before],
            &[
                ("consumer_ids", ids(&["consumer-1"])),
                ("activity_ids", ids(&["activity-1"])),
                ("delivery_ids", ids(&["delivery-1"])),
            ],
        );
        let deliveries: &[&str] = if redelivered {
            &["delivery-1", "delivery-2"]
        } else {
            &["delivery-1"]
        };
        bundle.set(
            "sandbox",
            Domain::G,
            &[Stage::Followup],
            &[
                ("active_binding_ids", ids(&[])),
                ("old_target_active", yes(false)),
                ("delivery_ids", ids(deliveries)),
            ],
        );
        bundle.event("signed_ingress_activity", Source::CmaegAudit, 2 * MILLI);
        bundle
    };
    assert_eq!(assess(ingress(false)), vec![]);
    assert_eq!(
        assess(ingress(true)),
        vec![Finding::Failed("retirement_exact_signed_ingress")]
    );
}

#[test]
fn erasure_and_outbox_imports_wait_for_their_producer_contracts() {
    let root = tempfile::tempdir().unwrap();
    for (variant, reason) in [
        ("account_erasure", "erasure_catalog_import_contract"),
        ("outbox_alert", "outbox_alert_import_contract"),
    ] {
        let bundle = Bundle::new(root.path(), variant, CaseClass::Fault);
        assert_eq!(assess(bundle), vec![Finding::Blocked(reason)]);
    }
}
