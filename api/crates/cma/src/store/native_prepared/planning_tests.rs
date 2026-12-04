use super::*;
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};

const NOW: &str = "2026-09-05T00:00:00Z";
const LATER: &str = "2026-09-05T00:01:00Z";
const EXPIRED: &str = "2026-09-05T00:30:01Z";

fn release(agent: &str, machine: Option<&str>) -> ReleasedRuntime {
    ReleasedRuntime {
        revision: 1,
        agent: agent.into(),
        machine: machine.map(Into::into),
        lane_revisions: None,
    }
}

fn target_doc(desired: Option<&NativePreparedPlan>, target: u8) -> Document {
    doc! {
        "_id": "target",
        "kind": "target",
        "target": i32::from(target),
        "plan": record_bson(&desired).unwrap(),
        "document_schema_version": super::super::DOCUMENT_SCHEMA_VERSION,
    }
}

fn reservation_doc(
    id: &str,
    plan: &NativePreparedPlan,
    state: WarmSandboxState,
    created_at: &str,
) -> Document {
    let mut payload = WarmSandbox::new(plan.warm_plan().clone(), created_at.into()).unwrap();
    payload.id = SandboxId(id.into());
    payload.state = state;
    let record = Record {
        plan: plan.clone(),
        payload,
        ownership: None,
    };
    let mut value = document(&record).unwrap();
    value.insert("lease_token", "lease-tok");
    value.insert("lease_until", LATER);
    value.insert("check_after", NOW);
    value
}

fn spec<'a>(
    desired: Option<&'a NativePreparedPlan>,
    plan_value: &'a Bson,
    target: u8,
    at: &'a str,
    machine: bool,
    release: &'a ReleasedRuntime,
) -> PlanSpec<'a> {
    PlanSpec {
        desired,
        plan_value,
        target,
        at,
        machine,
        release,
    }
}

#[test]
fn evaluate_plan_returns_unchanged_when_target_and_reservations_match() {
    let desired = super::super::tests::plan();
    let plan_value = record_bson(&Some(&desired)).unwrap();
    let previous = target_doc(Some(&desired), 2);
    let records = vec![
        reservation_doc("sbx_b", &desired, WarmSandboxState::Preparing, NOW),
        reservation_doc("sbx_a", &desired, WarmSandboxState::Preparing, NOW),
    ];
    let rel = release(&desired.warm.runtime_version, None);

    let decision = evaluate_plan(
        Some(&previous),
        records,
        &spec(Some(&desired), &plan_value, 2, LATER, false, &rel),
    )
    .unwrap();
    assert!(matches!(decision, PlanDecision::Unchanged));
}

#[test]
fn evaluate_plan_returns_unchanged_for_unconfigured_machine_lane() {
    let plan_value = record_bson(&Option::<&NativePreparedPlan>::None).unwrap();
    let rel = release(
        &format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
        None,
    );

    let decision =
        evaluate_plan(None, vec![], &spec(None, &plan_value, 0, NOW, true, &rel)).unwrap();
    assert!(matches!(decision, PlanDecision::Unchanged));
}

#[test]
fn evaluate_plan_returns_unchanged_while_retiring_reservations_occupy_max_capacity() {
    let desired = super::super::tests::plan();
    let plan_value = record_bson(&Some(&desired)).unwrap();
    let previous = target_doc(Some(&desired), 2);
    let records = vec![
        reservation_doc("sbx_1", &desired, WarmSandboxState::Retiring, NOW),
        reservation_doc("sbx_2", &desired, WarmSandboxState::Retiring, NOW),
    ];
    let rel = release(&desired.warm.runtime_version, None);

    let decision = evaluate_plan(
        Some(&previous),
        records,
        &spec(Some(&desired), &plan_value, 2, LATER, false, &rel),
    )
    .unwrap();
    assert!(matches!(decision, PlanDecision::Unchanged));
}

#[test]
fn evaluate_plan_requires_update_on_missing_target_or_refill_deficit() {
    let desired = super::super::tests::plan();
    let plan_value = record_bson(&Some(&desired)).unwrap();
    let rel = release(&desired.warm.runtime_version, None);

    // Missing target document requires initial write even if target == 0.
    let zero_value = record_bson(&Option::<&NativePreparedPlan>::None).unwrap();
    let decision =
        evaluate_plan(None, vec![], &spec(None, &zero_value, 0, NOW, false, &rel)).unwrap();
    assert!(matches!(
        decision,
        PlanDecision::Update {
            ref retiring,
            refill: 0
        } if retiring.is_empty()
    ));

    // Existing matching target with 1 reservation for target 2 requires refill = 1.
    let previous = target_doc(Some(&desired), 2);
    let records = vec![reservation_doc(
        "sbx_1",
        &desired,
        WarmSandboxState::Preparing,
        NOW,
    )];
    let decision = evaluate_plan(
        Some(&previous),
        records,
        &spec(Some(&desired), &plan_value, 2, LATER, false, &rel),
    )
    .unwrap();
    assert!(matches!(
        decision,
        PlanDecision::Update {
            ref retiring,
            refill: 1
        } if retiring.is_empty()
    ));
}

#[test]
fn evaluate_plan_retires_excess_and_expired_deterministically_by_id_order() {
    let desired = super::super::tests::plan();
    let plan_value = record_bson(&Some(&desired)).unwrap();
    let previous = target_doc(Some(&desired), 1);
    let rel = release(&desired.warm.runtime_version, None);

    // Unsorted input: in-Rust _id sort must retain sbx_a and retire sbx_b.
    let records = vec![
        reservation_doc("sbx_b", &desired, WarmSandboxState::Preparing, NOW),
        reservation_doc("sbx_a", &desired, WarmSandboxState::Preparing, NOW),
    ];
    let decision = evaluate_plan(
        Some(&previous),
        records,
        &spec(Some(&desired), &plan_value, 1, LATER, false, &rel),
    )
    .unwrap();
    let PlanDecision::Update { retiring, refill } = decision else {
        panic!("expected excess reservation retirement");
    };
    assert_eq!(refill, 0);
    assert_eq!(retiring.len(), 1);
    assert_eq!(retiring[0].0.as_str(), "sbx_b");
    assert_eq!(retiring[0].1.get_str("lease_token").ok(), Some("lease-tok"));
    assert_eq!(retiring[0].1.get_str("lease_until").ok(), Some(LATER));

    // Expired reservation must be retired.
    let expired = vec![reservation_doc(
        "sbx_a",
        &desired,
        WarmSandboxState::Preparing,
        NOW,
    )];
    let decision = evaluate_plan(
        Some(&previous),
        expired,
        &spec(Some(&desired), &plan_value, 1, EXPIRED, false, &rel),
    )
    .unwrap();
    let PlanDecision::Update { retiring, refill } = decision else {
        panic!("expected expired reservation retirement");
    };
    assert_eq!(retiring.len(), 1);
    assert_eq!(retiring[0].0.as_str(), "sbx_a");
    assert_eq!(refill, 1);
}

#[test]
fn evaluate_plan_fails_closed_on_corrupt_reservation_document() {
    let desired = super::super::tests::plan();
    let plan_value = record_bson(&Some(&desired)).unwrap();
    let previous = target_doc(Some(&desired), 1);
    let rel = release(&desired.warm.runtime_version, None);
    let corrupt = doc! {
        "_id": "sbx_corrupt",
        "kind": "reservation",
        "state": "ready",
        "record": "not-a-record",
    };

    let error = evaluate_plan(
        Some(&previous),
        vec![corrupt],
        &spec(Some(&desired), &plan_value, 1, LATER, false, &rel),
    )
    .err()
    .expect("corrupt reservation must fail closed");
    assert!(matches!(error, SandboxStoreError::Corrupt(_)));
}

#[test]
fn active_reservations_filter_uses_indexed_kind_and_active_states() {
    let agent = active_reservations_filter(false);
    assert_eq!(agent.get_str("kind").ok(), Some("reservation"));
    assert_eq!(
        agent.get("machine"),
        Some(&Bson::Document(doc! {"$ne": true}))
    );
    let machine = active_reservations_filter(true);
    assert_eq!(machine.get_str("kind").ok(), Some("reservation"));
    assert_eq!(machine.get("machine"), Some(&Bson::Boolean(true)));
}
