use cma_core_store::agent_inspection_park::{
    connection, filter, for_claim, for_recovery, marker_custody, rules, ClaimPark, ClaimStep,
    NumberedPark, RetainedClaim, RetainedRefusal, FIELD,
};
use layer2_core::agent_ownership::{OwnershipFailure, OwnershipToken};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer3_adapter::owner_protocol::{OwnershipFailureReason, OwnershipPhase};
use mongodb::bson::{doc, Bson, DateTime, Document};

const AGENT: &str = "agt_fixture";
const PARK: &str = "7f3a2b52-91a4-4c56-9d6e-0a9a3f1f0c11";

fn binding() -> Document {
    doc! {"runtime_id": "runtime", "runtime_version": "fixture", "bound_at": "fixture"}
}

fn conversation() -> Document {
    doc! {"conversation_id": "conversation", "runtime_generation": 1_i64, "settled_fence": 3_i64}
}

fn retained() -> Document {
    doc! {
        "version": 1_i64, "id": PARK, "revision": 4_i64, "epoch": 7_i64, "generation": 1_i64,
        "connection": conversation(), "binding": binding(),
        "phase": "challenge", "reason": "deadline", "http_status": Bson::Null,
    }
}

fn earlier_step() -> Document {
    doc! {
        "version": 1_i32, "id": PARK, "step": "publish_connection", "fence": 3_i64,
        "ready_at": "2026-01-01T00:00:00Z", "attempts": 1_i64, "binding": binding(),
    }
}

fn with(mut park: Document, field: &str, value: impl Into<Bson>) -> Document {
    park.insert(field, value);
    park
}

fn lease(kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(None, "operation".into(), kind, "worker".into(), 1_000).unwrap()
}

#[test]
fn the_filter_selects_parked_rows_or_the_others() {
    assert!(filter(false, true).is_empty() && filter(false, false).is_empty());
    let (parked, others) = (filter(true, true), filter(true, false));
    assert_eq!(parked[0], others[0]);
    assert_eq!(parked[2], others[2]);
    let selected = parked[1].get_document("$match").unwrap().get("$expr");
    let rest = others[1].get_document("$match").unwrap().get("$expr");
    assert_eq!(rest, Some(&doc! {"$not": [selected.cloned()]}.into()));
    let query = rules::hold_query();
    assert_eq!((query.version, query.no_fence), (1, 0));
    assert_eq!((query.fence_type, query.probe_type), ("long", "date"));
    assert_eq!(query.released_by, ["retry", "inspection_confirmed"]);
}

#[test]
fn only_a_complete_park_is_readable() {
    let park = marker_custody(AGENT, &retained()).unwrap().flags;
    assert!(!park.inspection_confirmed && !park.retry && !park.probe_pending);
    let consumed = with(with(retained(), "retry_claimed", true), "probe_spent", true);
    let confirmed = with(consumed.clone(), "inspection_confirmed", true);
    assert!(
        marker_custody(AGENT, &confirmed)
            .unwrap()
            .flags
            .inspection_confirmed
    );
    assert!(marker_custody(AGENT, &earlier_step())
        .unwrap()
        .connection
        .is_none());
    let mut unnamed = conversation();
    unnamed.insert("conversation_id", "");
    let mut unbound = binding();
    unbound.insert("runtime_id", "");
    for refused in [
        with(retained(), "version", 2_i64),
        with(retained(), "id", "park"),
        with(retained(), "binding", unbound),
        with(retained(), "retry", "true"),
        with(retained(), "probe_at", 5_000_i64),
        with(retained(), "epoch", 7_i32),
        with(retained(), "fence", 3_i64),
        with(retained(), "connection", unnamed),
        with(retained(), "inspection_confirmed", true),
        with(retained(), "operation", Bson::Null),
        with(earlier_step(), "step", "remove_everything_now"),
        with(earlier_step(), "attempts", i64::from(u32::MAX) + 1),
        with(earlier_step(), "connection", conversation()),
        with(earlier_step(), "operation", "operation"),
    ] {
        assert!(marker_custody(AGENT, &refused).is_err(), "{refused}");
    }
}

#[test]
fn only_a_settled_conversation_has_retained_custody() {
    let row = |envelope: Option<Bson>| {
        let mut row = doc! {"record": {"conversation": {
        "conversation_id": "conversation", "runtime_generation": 1_i64}}};
        if let Some(envelope) = envelope {
            row.insert("op_lease", envelope);
        }
        connection(&row).map(|found| found.get_i64("settled_fence").unwrap())
    };
    assert_eq!(row(None), Some(0));
    assert_eq!(row(Some(Bson::Null)), Some(0));
    assert_eq!(row(Some(doc! {"op_fence": 4_i32}.into())), Some(4));
    assert_eq!(row(Some(doc! {"op_fence": 0_i64}.into())), None);
    assert_eq!(
        row(Some(doc! {"op_fence": 4_i64, "op_id": "turn"}.into())),
        None
    );
    assert_eq!(row(Some(Bson::Boolean(false))), None);
    let nameless = doc! {"record": {"conversation": {
    "conversation_id": "", "runtime_generation": 1_i64}}};
    assert!(connection(&nameless).is_none());
    let undated = doc! {"record": {"conversation": {"conversation_id": "conversation"}}};
    assert!(connection(&undated).is_none());
}

#[test]
fn recovery_follows_the_progress_of_its_park() {
    let plan = |park: Document, binding: &Document| {
        for_recovery(AGENT, Some(&park.into()), &conversation(), binding, 8).unwrap()
    };
    assert!(matches!(
        for_recovery(AGENT, None, &conversation(), &binding(), 8).unwrap(),
        RetainedClaim::Proceed
    ));
    let mut moved = binding();
    moved.insert("runtime_id", "replacement");
    assert!(matches!(plan(retained(), &moved), RetainedClaim::Proceed));
    assert!(matches!(plan(retained(), &binding()), RetainedClaim::Hold));
    let probing = with(retained(), "probe_at", DateTime::from_millis(50));
    let requeued = with(probing.clone(), "retry", true);
    for (park, condition) in [(requeued, "$eq"), (probing, "$lte")] {
        let RetainedClaim::Consume { marker, due } = plan(park, &binding()) else {
            panic!("a released park is consumed");
        };
        assert!(due.contains_key(condition));
        assert!(!marker.contains_key("retry") && !marker.contains_key("probe_at"));
        assert_eq!(marker.get("generation"), Some(&Bson::Int64(2)));
        assert_eq!(marker.get("epoch"), Some(&Bson::Int64(8)));
        assert_ne!(marker.get_str("id").unwrap(), PARK);
    }
    let consumed = with(with(retained(), "retry_claimed", true), "probe_spent", true);
    let confirmed = with(consumed, "inspection_confirmed", true);
    assert!(matches!(
        plan(confirmed, &binding()),
        RetainedClaim::Retire(_)
    ));
    let last = with(with(retained(), "generation", i64::MAX), "retry", true);
    assert!(for_recovery(AGENT, Some(&last.into()), &conversation(), &binding(), 8).is_err());
}

#[test]
fn a_repeated_refusal_keeps_its_retained_park() {
    let (connection, binding) = (conversation(), binding());
    let refuse = |reason, prior: Option<Document>| {
        let refusal = RetainedRefusal {
            agent: AGENT,
            revision: 4,
            epoch: 7,
            connection: &connection,
            binding: &binding,
            failure: OwnershipFailure::new(OwnershipPhase::Challenge, reason),
        };
        refusal.marker(prior.map(Bson::Document).as_ref()).unwrap()
    };
    let (_, marker, probe) = refuse(OwnershipFailureReason::Deadline, None);
    assert!(probe && !marker.contains_key("probe_spent"));
    assert!(!refuse(OwnershipFailureReason::HttpAuthRefused, None).2);
    let (id, kept, probe) = refuse(OwnershipFailureReason::Deadline, Some(retained()));
    assert_eq!((id.as_str(), kept, probe), (PARK, retained(), false));
    let requeued = with(retained(), "retry", true);
    let (id, _, probe) = refuse(OwnershipFailureReason::Deadline, Some(requeued));
    assert!(id != PARK && probe);
    let probed = with(with(retained(), "retry_claimed", true), "probe_spent", true);
    let (id, marker, probe) = refuse(OwnershipFailureReason::Deadline, Some(probed));
    assert!(id != PARK && !probe);
    assert_eq!(marker.get("probe_spent"), Some(&Bson::Boolean(true)));
}

#[test]
fn a_numbered_park_schedules_one_probe() {
    use rules::{numbered_refusal, ParkFlags, PriorNumbered, RefusalPlan};
    let flags = ParkFlags {
        inspection_confirmed: false,
        retry: false,
        retry_claimed: false,
        probe_spent: false,
        probe_pending: true,
    };
    let prior = PriorNumbered {
        same_report: true,
        same_effect: true,
        flags,
    };
    let park = |probe_spent, probe| RefusalPlan::Park { probe_spent, probe };
    assert_eq!(numbered_refusal(None, "deadline"), park(false, true));
    assert_eq!(
        numbered_refusal(None, "local_capacity_refused"),
        park(false, false)
    );
    assert_eq!(
        numbered_refusal(Some(&prior), "deadline"),
        RefusalPlan::Replay
    );
    let consumed = PriorNumbered {
        flags: ParkFlags {
            retry_claimed: true,
            ..flags
        },
        ..prior
    };
    assert_eq!(
        numbered_refusal(Some(&consumed), "deadline"),
        park(true, false)
    );
}

#[test]
fn a_claim_consumes_only_its_own_park() {
    let agent = super::retained_decisions::agent();
    let mut sandbox = super::retained_decisions::sandbox();
    let runtime = mongodb::bson::deserialize_from_document(binding()).unwrap();
    sandbox.runtime = Some(runtime);
    let held = lease(MajorOpKind::StartAgent);
    let next = held.take_over("successor".into(), 400_000).unwrap();
    let row = |held: &ActiveOpLease, park: Document| {
        doc! {FIELD: park, "op_lease": mongodb::bson::serialize_to_bson(held).unwrap()}
    };
    let park = doc! {
        "version": 1_i64, "id": PARK, "operation": "operation", "binding": binding(),
        "fence": i64::try_from(held.op_fence).unwrap(),
        "originating_fence": i64::try_from(held.originating_fence()).unwrap(),
        "generation": 1_i64,
    };
    let claim = |enabled, held: &ActiveOpLease, park: &Document, next: &ActiveOpLease, now| {
        let row = row(held, park.clone());
        let claim = match for_claim(enabled, &row, &agent, &sandbox, next).unwrap() {
            ClaimStep::Settled(claim) => claim,
            ClaimStep::Probe(probe) => probe.settle(now).unwrap(),
        };
        match claim {
            ClaimPark::Proceed => "proceed",
            ClaimPark::Hold => "hold",
            ClaimPark::Retry(marker) => {
                assert_eq!(
                    marker.get("fence"),
                    Some(&Bson::Int64(i64::try_from(next.op_fence).unwrap()))
                );
                assert_eq!(marker.get("generation"), Some(&Bson::Int64(2)));
                assert_eq!(marker.get("retry_claimed"), Some(&Bson::Boolean(true)));
                "retry"
            }
        }
    };
    let at = |ms| Some(DateTime::from_millis(ms));
    let requeued = with(park.clone(), "retry", true);
    let probing = with(park.clone(), "probe_at", DateTime::from_millis(50));
    assert_eq!(claim(true, &held, &park, &next, at(50)), "hold");
    assert_eq!(claim(true, &held, &requeued, &next, None), "retry");
    assert_eq!(claim(true, &held, &probing, &next, at(50)), "retry");
    assert_eq!(claim(true, &held, &probing, &next, at(49)), "hold");
    assert_eq!(claim(true, &held, &probing, &next, None), "hold");
    assert_eq!(claim(false, &held, &park, &next, None), "proceed");
    assert_eq!(claim(true, &held, &park, &held, None), "proceed");
    let foreign = with(park.clone(), "operation", "other");
    assert_eq!(claim(true, &held, &foreign, &next, None), "proceed");
    let confirmed = with(park.clone(), "inspection_confirmed", true);
    assert_eq!(claim(true, &held, &confirmed, &next, None), "proceed");
    let stop = lease(MajorOpKind::StopAgent);
    assert_eq!(claim(true, &stop, &park, &stop, None), "hold");
}

#[test]
fn only_the_lease_owner_may_park() {
    let agent = super::retained_decisions::agent();
    let failure = OwnershipFailure::new(
        OwnershipPhase::Challenge,
        OwnershipFailureReason::TransportUnavailable,
    );
    let owner = OwnershipToken {
        agent_id: agent.id.clone(),
        instance_id: "worker".into(),
        epoch: 7,
        protocol: 1,
    };
    let held = lease(MajorOpKind::StartAgent);
    let park = NumberedPark::new(&owner, &agent, &held, failure).unwrap();
    assert_eq!(park.unwrap().epoch, 7);
    let displaced = OwnershipToken {
        instance_id: "other-worker".into(),
        ..owner
    };
    let refused = NumberedPark::new(&displaced, &agent, &held, failure).unwrap();
    assert!(refused.is_none());
}

#[test]
fn a_confirmation_needs_its_own_claim() {
    use rules::{
        confirmation_admitted, confirmation_plan, confirmation_proof, confirmation_query,
        ConfirmMarker, ConfirmOwner, ConfirmPlan, ConfirmQuery, StoredProof,
    };
    let start = lease(MajorOpKind::StartAgent);
    let stop = lease(MajorOpKind::StopAgent)
        .take_over("successor".into(), 400_000)
        .unwrap();
    let owner = |instance| ConfirmOwner {
        agent: AGENT,
        instance,
    };
    assert!(confirmation_admitted(AGENT, Some(&owner("worker")), &start));
    assert!(!confirmation_admitted(AGENT, Some(&owner("other")), &start));
    assert!(!confirmation_admitted(AGENT, None, &start));
    let query = |before_deadline, origin_stored| ConfirmQuery {
        before_deadline,
        origin_stored,
    };
    assert_eq!(confirmation_query(&start), query(true, false));
    assert_eq!(confirmation_query(&stop), query(false, true));
    let complete = StoredProof::Document {
        id: true,
        binding: true,
    };
    assert_eq!(
        confirmation_proof(StoredProof::Null, false),
        ConfirmPlan::Settled
    );
    assert_eq!(confirmation_proof(complete, true), ConfirmPlan::Confirm);
    assert_eq!(confirmation_proof(complete, false), ConfirmPlan::Conflict);
    assert_eq!(
        confirmation_proof(StoredProof::Other, true),
        ConfirmPlan::Conflict
    );
    let marker = ConfirmMarker {
        proof_id: PARK,
        id: Some(PARK),
        same_runtime: true,
        same_binding: true,
        retry_claimed: Some(true),
        operation: Some("operation"),
        fence: i64::try_from(stop.op_fence).ok(),
        originating_fence: i64::try_from(stop.originating_fence()).ok(),
        inspection_confirmed: None,
    };
    assert_eq!(confirmation_plan(&marker, &stop), ConfirmPlan::Confirm);
    assert_eq!(confirmation_plan(&marker, &start), ConfirmPlan::Conflict);
    let settled = ConfirmMarker {
        inspection_confirmed: Some(true),
        ..marker
    };
    assert_eq!(confirmation_plan(&settled, &stop), ConfirmPlan::Settled);
    let waiting = ConfirmMarker {
        retry_claimed: None,
        ..settled
    };
    assert_eq!(confirmation_plan(&waiting, &stop), ConfirmPlan::Conflict);
}
