use super::{as_read, billing_hold, rules};
use layer2_core::account_deletion::ErasureBlock;
use mongodb::bson::{doc, Bson};

#[test]
fn only_an_empty_list_without_a_pending_claim_is_settled() {
    for (pending, windows, hold) in [
        (false, Some(0), None),
        (true, Some(0), Some("unsettled")),
        (false, Some(2), Some("unsettled")),
        (true, Some(2), Some("unsettled")),
        (false, None, Some("damaged")),
        (true, None, Some("damaged")),
    ] {
        let found = rules::billing_hold(pending, windows, "unsettled", "damaged");
        assert_eq!(found, hold, "{pending} {windows:?}");
    }
}

#[test]
fn a_billing_row_holds_by_its_stored_columns() {
    let damaged = || {
        Some(ErasureBlock::CorruptRecord {
            collection: "sandbox_billing_state".into(),
        })
    };
    let unsettled = || Some(ErasureBlock::BillingSettlementPending);
    for (row, hold) in [
        (doc! {"pending": Bson::Null, "windows": []}, None),
        (doc! {"windows": []}, None),
        (
            doc! {"pending": {"claim": "open"}, "windows": []},
            unsettled(),
        ),
        (doc! {"pending": Bson::Null, "windows": [{}]}, unsettled()),
        (
            doc! {"pending": Bson::Null, "windows": {"0": {}}},
            damaged(),
        ),
        (
            doc! {"pending": Bson::Null, "windows": Bson::Null},
            damaged(),
        ),
        (doc! {"pending": Bson::Null}, damaged()),
        (
            doc! {"pending": Bson::Undefined, "windows": []},
            unsettled(),
        ),
    ] {
        assert_eq!(billing_hold(&row), hold, "{row}");
    }
}

#[test]
fn a_read_field_is_fenced_by_its_type_and_its_content() {
    for read in [
        Bson::Null,
        Bson::Undefined,
        Bson::Array(vec![]),
        Bson::Int64(7),
        Bson::from("$owner_id"),
    ] {
        let literal = doc! {"$literal": &read};
        assert_eq!(
            as_read("pending", Some(&read)),
            doc! {"$and": [
                {"$eq": [{"$type": "$pending"}, {"$type": &literal}]},
                {"$eq": ["$pending", literal]},
            ]}
        );
    }
    let missing = doc! {"$eq": [{"$type": "$pending"}, "missing"]};
    assert_eq!(as_read("pending", None), missing);
}
