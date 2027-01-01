use cma_core_store::work_lease_renewal::{render_renewal_deadline, rules::*};
use mongodb::bson::{doc, DateTime};

#[test]
fn renewal_policy_and_bson_deadline() {
    assert_eq!(renewal_expiry_millis(Some(2)), Some(2_000));
    assert_eq!(renewal_expiry_millis(None), None);
    assert_eq!(renewal_expiry_millis(Some(u64::MAX)), None);
    assert_eq!(legacy_remaining_millis(-17), 0);
    assert_eq!(legacy_remaining_millis(8), 8);
    let until = DateTime::from_millis(2_000);
    let capped =
        doc! {"$min":[until, {"$dateAdd":{"startDate":"$$NOW","unit":"second","amount":15_i64}}]};
    assert_eq!(
        render_renewal_deadline(until, true),
        doc! {"$max":["$work_lease_expires_at", {"$dateToString":{
            "format":"%Y-%m-%dT%H:%M:%SZ","date":capped.clone(),"timezone":"UTC",
        }}]}
    );
    assert_eq!(
        render_renewal_deadline(until, false),
        doc! {"$max":["$work_lease_expires_at", {"$dateToString":{
            "format":"%Y-%m-%dT%H:%M:%SZ","date":{"$cond":[
                {"$eq":["$record.work.authority_protocol","renewed_v1"]},capped,until,
            ]},"timezone":"UTC",
        }}]}
    );
}
