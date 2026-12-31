use cma_core_store::outbox_effect_match::{exact_field, finish_claim_filter, restrict_effect};
use mongodb::bson::{doc, Bson};

#[test]
fn outbox_effect_match_preserves_literal_and_roster() {
    assert_eq!(
        exact_field("$claim", None),
        doc! {"$eq": [{"$type": "$claim"}, "missing"]}
    );
    assert_eq!(
        exact_field("$claim", Some(&Bson::Null)),
        doc! {"$eq": ["$claim", {"$literal": Bson::Null}]}
    );
    let mut filter = doc! {"status":"pending","$expr":{"$and":[{"$eq":[1,1]}]}};
    let effect = doc! {
        "name": "$other_field", "fence": 7_i64, "payload": ["named", "$item"], "extra": true
    };
    restrict_effect(&mut filter, &effect, &["fence", "claim", "name", "payload"]);
    assert_eq!(
        filter,
        doc! {"status":"pending", "$expr":{"$and":[
            {"$eq":[1,1]},
            {"$eq":["$fence",{"$literal":7_i64}]},
            {"$eq":[{"$type":"$claim"},"missing"]},
            {"$eq":["$name",{"$literal":"$other_field"}]},
            {"$eq":["$payload",{"$literal":["named","$item"]}]}
        ]}}
    );
    assert_ne!(
        exact_field("$fence", Some(&Bson::Int32(7))),
        exact_field("$fence", Some(&Bson::Int64(7)))
    );
}

#[test]
fn finish_claim_filter_keeps_the_exact_claim_and_roster() {
    let claim = doc! {"member": "$worker", "expires_at_ms": 71_i64};
    let effect = doc! {"claim": &claim, "attempts": 3_i32, "extra": true};
    assert_eq!(
        finish_claim_filter("debt", 11, &effect, &["attempts"]),
        doc! {"_id":"debt", "status":"pending", "$expr":{"$and":[
            {"$eq":["$status","pending"]},
            {"$eq":[{"$type":"$claim_revision"},"long"]},
            {"$eq":["$claim_revision",11_i64]},
            {"$eq":["$claim",{"$literal":&claim}]},
            {"$gt":["$claim.expires_at_ms",{"$toLong":"$$NOW"}]},
            {"$eq":["$attempts",{"$literal":3_i32}]}
        ]}}
    );

    let missing = finish_claim_filter("debt", 11, &doc! {}, &[]);
    let null = finish_claim_filter("debt", 11, &doc! {"claim": Bson::Null}, &[]);
    let claim_clause = |filter: &mongodb::bson::Document| {
        filter
            .get_document("$expr")
            .unwrap()
            .get_array("$and")
            .unwrap()[3]
            .clone()
    };
    assert_eq!(
        claim_clause(&missing),
        Bson::Document(doc! {"$eq":[{"$type":"$claim"},"missing"]})
    );
    assert_eq!(
        claim_clause(&null),
        Bson::Document(doc! {"$eq":["$claim",{"$literal":Bson::Null}]})
    );
}
