//! Revive and image-update bundles imported through the gate's case reader.

use super::{
    definitions,
    import_fixture::{ids, int, val, yes, Bundle, MILLI, SECOND},
    validate_imported_transition, Finding,
};
use crate::alv2::types::{CaseClass, Domain, FaultKind, Source, Stage, SubjectRole};

const AGENTS: [&str; 3] = ["agent-1", "agent-2", "agent-3"];
const HOME_BYTES: i64 = 68_719_476_736;

fn assess(bundle: Bundle<'_>) -> Vec<Finding> {
    let root = bundle.root;
    let variant = bundle.sample.variant.clone();
    let class = bundle.sample.class;
    let (manifest, result) = bundle.finish();
    let case = definitions()
        .iter()
        .find(|case| case.variant == variant.as_str() && case.class == class)
        .unwrap();
    validate_imported_transition(case, &manifest, &result, root)
}

fn home(bundle: &mut Bundle<'_>, image: &str) {
    bundle.set(
        "sandbox",
        Domain::K,
        &[Stage::Before],
        &[("pvc_ref", val("home")), ("claim_ids", ids(&["claim"]))],
    );
    bundle.set(
        "sandbox",
        Domain::K,
        &[Stage::Settled],
        &[
            ("pvc_ref", val("home")),
            ("bound_pvc_ids", ids(&["home"])),
            ("pvc_capacity_bytes", int(HOME_BYTES)),
            ("pvc_access_mode", val("RWOP")),
            ("image_sha256", val(image)),
            ("pod_ids", ids(&[])),
            ("claim_ids", ids(&["claim"])),
        ],
    );
    bundle.set(
        "sandbox",
        Domain::R,
        &[Stage::Before, Stage::Settled],
        &[
            ("data_sha256", val("data")),
            ("history_sha256", val("history")),
        ],
    );
}

fn summary(bundle: &mut Bundle<'_>, facts: &[(&str, crate::alv2::types::FactValue)]) {
    for (key, value) in facts {
        bundle.fact(key, value.clone(), Source::Runner);
    }
}

fn revive<'r>(
    root: &'r std::path::Path,
    variant: &str,
    class: CaseClass,
    failed: &[&str],
) -> Bundle<'r> {
    let mut bundle = Bundle::new(root, variant, class);
    bundle.subject("sandbox", SubjectRole::Primary, Some("revive-operation"));
    for agent in AGENTS {
        bundle.subject(agent, SubjectRole::Child, None);
        let session = format!("{agent}-session");
        bundle.set(
            agent,
            Domain::R,
            &[Stage::Before, Stage::Settled],
            &[("session_ids", ids(&[&session]))],
        );
        let state = if failed.contains(&agent) {
            "failed"
        } else {
            "ready"
        };
        bundle.set(
            agent,
            Domain::M,
            &[Stage::Settled],
            &[("agent_state", val(state))],
        );
    }
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Before],
        &[
            ("sandbox_state", val("paused")),
            ("image_sha256", val("image-original")),
            ("agent_ids", ids(&AGENTS)),
        ],
    );
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Settled],
        &[
            ("sandbox_state", val("active")),
            ("image_sha256", val("image-original")),
        ],
    );
    home(&mut bundle, "image-original");
    bundle.fact(
        "active_default_image_sha256",
        val("image-released"),
        Source::MongoMajority,
    );
    bundle.event("dispatch", Source::Runner, MILLI);
    bundle.event("terminal", Source::Runner, 3 * SECOND);
    bundle.measure("e2e", "dispatch", "terminal");
    summary(
        &mut bundle,
        &[
            ("original_image_sha256", val("image-original")),
            ("launched_image_sha256", val("image-original")),
            ("original_pvc_ref", val("home")),
            ("final_pvc_ref", val("home")),
            ("healthy_child_count", int(3 - failed.len() as i64)),
            ("failed_child_count", int(failed.len() as i64)),
            ("sandbox_state_after", val("active")),
        ],
    );
    bundle
}

#[test]
fn imported_revive_reopens_original_sessions_on_the_recorded_image() {
    let root = tempfile::tempdir().unwrap();
    for class in [CaseClass::Sla, CaseClass::Realism] {
        assert_eq!(
            assess(revive(root.path(), "revive_manual", class, &[])),
            vec![]
        );
    }
    let mut released = revive(
        root.path(),
        "revive_original_after_release",
        CaseClass::Fault,
        &[],
    );
    released.fault(FaultKind::OtherApproved, &["sandbox"]);
    assert_eq!(assess(released), vec![]);

    // The new Pod running the released default image is an implicit upgrade.
    let mut upgraded = revive(
        root.path(),
        "revive_original_after_release",
        CaseClass::Fault,
        &[],
    );
    upgraded.fault(FaultKind::OtherApproved, &["sandbox"]);
    upgraded.set(
        "sandbox",
        Domain::K,
        &[Stage::Settled],
        &[("image_sha256", val("image-released"))],
    );
    upgraded.fact(
        "launched_image_sha256",
        val("image-released"),
        Source::Runner,
    );
    assert_eq!(
        assess(upgraded),
        vec![Finding::Failed("revive_uses_original_image")]
    );

    // A summary that disagrees with the authority records is rejected.
    let mut claimed = revive(root.path(), "revive_manual", CaseClass::Sla, &[]);
    claimed.fact("healthy_child_count", int(2), Source::Runner);
    assert_eq!(
        assess(claimed),
        vec![Finding::Failed("healthy_child_count")]
    );
}

#[test]
fn imported_revive_isolates_only_the_operator_selected_session() {
    let root = tempfile::tempdir().unwrap();
    let invalid = |failed: &[&str]| {
        let mut bundle = revive(
            root.path(),
            "revive_one_session_invalid",
            CaseClass::Fault,
            failed,
        );
        bundle.fault(FaultKind::SavedSessionInvalid, &["agent-2"]);
        bundle.fact("invalid_child_ref", val("agent-2"), Source::Runner);
        bundle.fact(
            "only_invalid_child_failed",
            yes(failed == ["agent-2"]),
            Source::Runner,
        );
        bundle
    };
    assert_eq!(assess(invalid(&["agent-2"])), vec![]);
    assert_eq!(
        assess(invalid(&["agent-1", "agent-2"])),
        vec![Finding::Failed("revive_child_session")]
    );
    let mut unreceipted = revive(
        root.path(),
        "revive_one_session_invalid",
        CaseClass::Fault,
        &["agent-2"],
    );
    unreceipted.fact("invalid_child_ref", val("agent-2"), Source::Runner);
    unreceipted.fact("only_invalid_child_failed", yes(true), Source::Runner);
    assert_eq!(
        assess(unreceipted),
        vec![Finding::Blocked("revive_invalid_child_identity")]
    );
}

fn timeout<'r>(root: &'r std::path::Path, variant: &str, commit_at: u128) -> Bundle<'r> {
    let mut bundle = Bundle::new(root, variant, CaseClass::Fault);
    bundle.subject("sandbox", SubjectRole::Primary, Some("revive-operation"));
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Before],
        &[("sandbox_state", val("paused"))],
    );
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Terminal],
        &[("op_fence", int(4)), ("generation", int(2))],
    );
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Settled],
        &[("sandbox_state", val("paused"))],
    );
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Followup],
        &[
            ("sandbox_state", val("paused")),
            ("active_lease_ids", ids(&[])),
        ],
    );
    home(&mut bundle, "image-original");
    bundle.fault(FaultKind::SchedulingPending, &["sandbox"]);
    for (name, source, at) in [
        ("dispatch", Source::Runner, MILLI),
        ("durable_admitted", Source::MongoMajority, 2 * MILLI),
        ("deadline", Source::MongoMajority, 2 * MILLI + 480 * SECOND),
        ("rollback_entered", Source::MongoMajority, 482 * SECOND),
        ("pod_absence_confirmed", Source::K8sOperator, 483 * SECOND),
        ("rollback_commit", Source::MongoMajority, commit_at),
        ("terminal", Source::Runner, 485 * SECOND),
    ] {
        bundle.event(name, source, at);
    }
    bundle.measure("e2e", "dispatch", "terminal");
    summary(
        &mut bundle,
        &[
            ("original_pvc_ref", val("home")),
            ("final_pvc_ref", val("home")),
            ("sandbox_state_after", val("paused")),
            ("partial_pod_count", int(0)),
            ("partial_claim_count", int(0)),
            ("retry_admissible", yes(true)),
        ],
    );
    bundle
}

#[test]
fn imported_revive_timeout_proves_physical_rollback_before_paused() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        assess(timeout(root.path(), "revive_pending_timeout", 484 * SECOND)),
        vec![]
    );
    assert_eq!(
        assess(timeout(
            root.path(),
            "revive_pending_timeout",
            482 * SECOND + 500 * MILLI
        )),
        vec![Finding::Failed("sandbox_rollback_order")]
    );

    let message = |state: &str| {
        let mut bundle = timeout(root.path(), "revive_message_timeout", 484 * SECOND);
        bundle.subject(
            "command-1",
            SubjectRole::AffectedOperation,
            Some("message-operation"),
        );
        bundle.set(
            "sandbox",
            Domain::M,
            &[Stage::Before],
            &[("unfinished_command_ids", ids(&["command-1"]))],
        );
        bundle.set(
            "sandbox",
            Domain::M,
            &[Stage::Settled],
            &[("unfinished_command_ids", ids(&[]))],
        );
        bundle.set(
            "command-1",
            Domain::M,
            &[Stage::Settled],
            &[("command_state", val(state))],
        );
        bundle.fact(
            "queued_command_settled",
            yes(state == "failed"),
            Source::Runner,
        );
        bundle
    };
    assert_eq!(assess(message("failed")), vec![]);
    assert_eq!(
        assess(message("cancelled")),
        vec![Finding::Blocked("parked_command_settlement")]
    );
}

fn update<'r>(
    root: &'r std::path::Path,
    variant: &str,
    class: CaseClass,
    final_image: &str,
) -> Bundle<'r> {
    let mut bundle = Bundle::new(root, variant, class);
    let paused = variant.starts_with("update_paused");
    bundle.subject("sandbox", SubjectRole::Primary, Some("update-operation"));
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Before],
        &[
            (
                "sandbox_state",
                val(if paused { "paused" } else { "active" }),
            ),
            ("image_sha256", val("image-original")),
        ],
    );
    bundle.set(
        "sandbox",
        Domain::M,
        &[Stage::Settled],
        &[
            ("sandbox_state", val("active")),
            ("image_sha256", val(final_image)),
        ],
    );
    home(&mut bundle, final_image);
    bundle.fact(
        "target_image_sha256",
        val("image-target"),
        Source::MongoMajority,
    );
    bundle.fact(
        "rollback_image_sha256",
        val("image-original"),
        Source::MongoMajority,
    );
    bundle.event("dispatch", Source::Runner, MILLI);
    if paused {
        bundle.subject(
            "revive-stage",
            SubjectRole::AffectedOperation,
            Some("revive-operation"),
        );
        bundle.set(
            "revive-stage",
            Domain::M,
            &[Stage::Terminal],
            &[("image_sha256", val("image-original"))],
        );
        bundle.event("original_active", Source::MongoMajority, 4 * SECOND);
        bundle.measure("revive_leg", "dispatch", "original_active");
        bundle.fact("followup_intent_cleared", yes(true), Source::MongoMajority);
        bundle.fact("first_leg_original_image", yes(true), Source::Runner);
    }
    bundle.event("target_admitted", Source::MongoMajority, 5 * SECOND);
    bundle.event("terminal", Source::Runner, 20 * SECOND);
    bundle.measure("e2e", "dispatch", "terminal");
    if paused {
        bundle.measure("update_leg", "target_admitted", "terminal");
    }
    summary(
        &mut bundle,
        &[
            ("original_image_sha256", val("image-original")),
            ("final_image_sha256", val(final_image)),
            ("data_sha256_before", val("data")),
            ("data_sha256_after", val("data")),
            ("history_sha256_before", val("history")),
            ("history_sha256_after", val("history")),
            ("final_state", val("active")),
            ("distinct_stage_op_count", int(if paused { 2 } else { 1 })),
        ],
    );
    bundle
}

fn bad_target(bundle: &mut Bundle<'_>, absent_at: u128) {
    bundle.fault(FaultKind::RuntimeBadTarget, &["sandbox"]);
    bundle.event("bad_target_absent", Source::K8sOperator, absent_at);
    bundle.event("rollback_launch", Source::K8sOperator, 12 * SECOND);
    bundle.event("rollback_image_ready", Source::Runtime, 15 * SECOND);
    bundle.measure("rollback_leg", "rollback_launch", "rollback_image_ready");
    bundle.fact("bad_target_pod_count", int(0), Source::K8sOperator);
    bundle.fact("rollback_notice_observed", yes(true), Source::Runner);
}

#[test]
fn imported_update_verifies_target_two_stage_and_anchored_fallback() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        assess(update(
            root.path(),
            "update_active",
            CaseClass::Sla,
            "image-target"
        )),
        vec![]
    );
    assert_eq!(
        assess(update(
            root.path(),
            "update_paused",
            CaseClass::Sla,
            "image-target"
        )),
        vec![]
    );
    let mut restored = update(
        root.path(),
        "update_bad_start",
        CaseClass::Fault,
        "image-original",
    );
    bad_target(&mut restored, 10 * SECOND);
    assert_eq!(assess(restored), vec![]);

    // The original image cannot launch while the rejected target still runs.
    let mut overlapping = update(
        root.path(),
        "update_bad_start",
        CaseClass::Fault,
        "image-original",
    );
    bad_target(&mut overlapping, 13 * SECOND);
    assert_eq!(
        assess(overlapping),
        vec![Finding::Failed("bad_target_absent_before_original_launch")]
    );

    // An update anchored on its own target image has nothing to roll back to.
    let mut single_stage = update(root.path(), "update_active", CaseClass::Sla, "image-target");
    single_stage.fact(
        "rollback_image_sha256",
        val("image-target"),
        Source::MongoMajority,
    );
    assert_eq!(
        assess(single_stage),
        vec![Finding::Failed("update_rollback_anchor")]
    );
}
