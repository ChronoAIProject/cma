use cma_core_store::outbox_effect_match::{exact_field, restrict_effect};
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
