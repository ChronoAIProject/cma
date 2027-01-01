use super::{usage_filter, usage_hold, ErasureBlock};
use mongodb::bson::{doc, Bson};

#[test]
fn only_a_boolean_delivery_releases_a_claimed_event() {
    let unsettled = || Some(ErasureBlock::BillingSettlementPending);
    let damaged = || {
        Some(ErasureBlock::CorruptRecord {
            collection: "sandbox_usage_events".into(),
        })
    };
    for (row, enabled, hold) in [
        (doc! {}, false, None),
        (doc! {}, true, unsettled()),
        (doc! {"billing_delivered": Bson::Null}, true, damaged()),
        (doc! {"billing_delivered": Bson::Null}, false, None),
        (doc! {"billing_delivered": false}, true, unsettled()),
        (
            doc! {"billing_delivered": true, "billing_claim": "claim"},
            true,
            None,
        ),
        (
            doc! {"billing_delivered": false, "billing_claim": "claim"},
            false,
            unsettled(),
        ),
        (
            doc! {"billing_delivered": false, "billing_claim": [Bson::Null]},
            false,
            unsettled(),
        ),
        (
            doc! {"billing_delivered": [true], "billing_claim": Bson::Null},
            true,
            damaged(),
        ),
        (
            doc! {"billing_delivered": "true", "billing_claim": 0},
            false,
            damaged(),
        ),
        (doc! {"billing_delivered": [true]}, false, None),
        (
            doc! {"billing_delivered": false, "billing_claim": Bson::Undefined},
            false,
            unsettled(),
        ),
    ] {
        assert_eq!(
            usage_hold(&row, enabled),
            hold,
            "{row:?}, enabled={enabled}"
        );
    }
}

#[test]
fn usage_delete_predicates_match_only_the_stored_value_itself() {
    let itself = doc! {"$type": ["array", "undefined"]};
    let delivered = doc! {"billing_delivered": {"$eq": true, "$not": &itself}};
    assert_eq!(usage_filter(true), delivered);
    assert_eq!(
        usage_filter(false),
        doc! {"$or": [
            {"billing_claim": {"$eq": Bson::Null, "$not": itself}},
            delivered,
        ]}
    );
}
