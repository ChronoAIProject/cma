use super::{codec, AdmittedPlan, Candidate, PlanStore};
use crate::{
    ingress::routing_plan::fixture, records::RecordClient, telemetry::timing::IngressTiming,
};
use std::{sync::Arc, time::Instant};

#[tokio::test]
async fn local_dispatch_keeps_the_original_ingress_clock_and_duplicate_winner() {
    let plans = PlanStore::new(
        RecordClient::new("http://127.0.0.1:9", "synthetic-service").unwrap(),
        Arc::new(fixture::keys()),
    );
    let request = fixture::request(fixture::targets, fixture::message("timing"));
    let candidate = Candidate::prepare(
        &request,
        &fixture::routed(&request),
        b"source",
        &fixture::keys(),
        fixture::NOW,
    )
    .unwrap();
    let plan: AdmittedPlan = codec::decode(&candidate.bytes).unwrap();
    let original = IngressTiming::new("custom");
    original.received();
    let duplicate = IngressTiming::new("telegram");
    duplicate.received();
    plans.remember_candidate_timing(&candidate, Some(&original));
    let dispatch = plans.clone();
    // The association exists before persistence can make a root visible to a scan.
    assert_eq!(dispatch.ingress_timing(&plan).unwrap().source(), "custom");
    plans.remember_ingress_timing(&plan, Some(&duplicate));
    let timing = dispatch.ingress_timing(&plan).unwrap().with_attempt(None);
    timing.written(Instant::now());
    assert!(!original.header().contains("not_written"));
    assert!(duplicate.header().contains("not_written"));
    let mut conflicting = plan;
    conflicting.request_hash = "another-candidate".into();
    assert!(dispatch.ingress_timing(&conflicting).is_none());
}
