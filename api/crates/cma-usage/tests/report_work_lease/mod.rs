use cma_usage::report_work_lease::{
    claim_filter, claim_update, lease_fence, pressure_write, report_pressure_retry,
    report_work_deadline, CLAIM_SECONDS,
};
use mongodb::bson::doc;

#[test]
fn report_work_lease_preserves_exact_claim_and_deferral() {
    assert_eq!(CLAIM_SECONDS, 70);
    assert_eq!(report_work_deadline(40, CLAIM_SECONDS), Some(110));
    assert_eq!(report_work_deadline(u64::MAX - 69, CLAIM_SECONDS), None);
    assert_eq!(
        claim_filter(40),
        doc! {"logical_expires_at":{"$gt":40_i64},"$or":[
            {"state":"pending"},
            {"state":"running","lease_until":{"$lte":40_i64}},
            {"kind":"retained_view_v1","state":"view_pending"},
            {"kind":"retained_view_v1","state":"view_running","lease_until":{"$lte":40_i64}},
        ]}
    );
    assert_eq!(
        claim_update("worker", 110),
        vec![doc! {"$set":{
            "state":{"$cond":[{"$eq":["$kind","retained_view_v1"]},"view_running","running"]},
            "lease_holder":"worker","lease_until":110_i64,"bytes":0_i64,
            "generation":{"$add":["$generation",1_i64]},
        }}]
    );

    let clock = doc! {"$toLong":{"$divide":[{"$toLong":"$$NOW"},1000_i64]}};
    let retained = lease_fence("report", 1, "worker", true);
    let expected = doc! {"_id":"report","generation":1_i64,"lease_holder":"worker",
    "state":"view_running","$expr":{"$and":[
        {"$gt":["$lease_until",&clock]}, {"$gt":["$logical_expires_at",&clock]},
    ]}};
    assert_eq!(retained, expected);
    let ordinary = lease_fence("report", 1, "worker", false);
    assert_eq!(ordinary.get_str("state").unwrap(), "running");

    let retry = report_pressure_retry(1).unwrap();
    let (filter, changes) = pressure_write(retained, 41, 42, &retry).unwrap();
    let mut expected = expected;
    expected.insert("created_at", doc! {"$gte":11_i64});
    expected.insert("logical_expires_at", doc! {"$gt":112_i64});
    assert_eq!(filter, expected);
    assert_eq!(
        changes,
        vec![doc! {"$set":{
            "lease_holder":"","lease_until":{"$add":[clock,5_i64]},
        }}]
    );
    let (early, _) = pressure_write(ordinary, 29, 42, &retry).unwrap();
    assert_eq!(
        early.get_document("created_at").unwrap(),
        &doc! {"$gte":0_i64}
    );
    assert!(report_pressure_retry(2).is_none());
}
