use crate::billing_authority::AuthorityObservation;
use crate::billing_format::{observe_pair, BillingAuthorityRow, PROTOCOL, VERSION};
use cma_types::StoreError;
use mongodb::{bson::{doc, Document}, Database};
use std::time::Duration;

pub use crate::billing_format::{FLOOR_ID, STATE_ID};

// formal: no decision — Construct the two fixed migration proposal documents.
pub fn proposed_documents() -> [Document; 2] {
    [
        doc! {"_id":FLOOR_ID,"document_schema_version":VERSION,
            "protocol":PROTOCOL,"minimum_reader":1_i64},
        doc! {"_id":STATE_ID,"document_schema_version":VERSION,
            "protocol":PROTOCOL,"revision":1_i64,"epoch":0_i64,"mode":"legacy"},
    ]
}

// formal: no decision — Encode the fixed supported envelope in BSON query syntax.
pub fn recognized_envelopes() -> Document {
    doc! {"$and":[
        {"_id":{"$in":[STATE_ID,FLOOR_ID]}},
        {"document_schema_version":VERSION},
        {"document_schema_version":{"$type":"long"}},
        {"document_schema_version":{"$not":{"$type":"array"}}}
    ]}
}

// formal: core — Use exact BSON arity and type-specific fields for the checked pair. | billing_format::observe_pair
pub fn decode_pair(rows: Vec<Document>) -> Result<AuthorityObservation, StoreError> {
    let fields: Vec<_> = rows
        .iter()
        .map(|row| BillingAuthorityRow {
            fields: row.len(),
            id: row.get_str("_id").ok(),
            version: row.get_i64("document_schema_version").ok(),
            protocol: row.get_str("protocol").ok(),
            minimum_reader: row.get_i64("minimum_reader").ok(),
            revision: row.get_i64("revision").ok(),
            epoch: row.get_i64("epoch").ok(),
            mode: row.get_str("mode").ok(),
        })
        .collect();
    observe_pair(&fields).map_err(|_| {
        StoreError::Malformed("billing authority records are incomplete or unsupported".into())
    })
}

// formal: no decision — Combine the existing unsupported-row filter with the fixed format exclusion.
pub fn exclude_known_envelopes(unsupported: Document) -> Document {
    doc! {"$and":[unsupported,{"$nor":[recognized_envelopes()]}]}
}

// formal: core — Read the bounded MongoDB snapshot, then apply the exact pair and compatibility rules. | billing_format::observe_pair | billing_authority::AuthorityObservation::require_legacy_compatible
pub async fn require_legacy_compatible(
    database: &Database,
    settings_collection: &str,
    observe_driver_failure: impl Fn(&mongodb::error::Error),
) -> Result<(), StoreError> {
    let unavailable = |error| {
        observe_driver_failure(&error);
        StoreError::Unavailable("billing authority compatibility read unavailable".into())
    };
    let mut session = database
        .client()
        .start_session()
        .snapshot(true)
        .await
        .map_err(&unavailable)?;
    let mut cursor = database
        .collection::<Document>(settings_collection)
        .find(doc! {"_id":{"$in":[STATE_ID,FLOOR_ID]}})
        .hint(mongodb::options::Hint::Name("_id_".into()))
        .limit(3)
        .max_time(Duration::from_secs(2))
        .session(&mut session)
        .await
        .map_err(&unavailable)?;
    let mut rows = Vec::new();
    while let Some(row) = cursor
        .next(&mut session)
        .await
        .transpose()
        .map_err(&unavailable)?
    {
        rows.push(row);
    }
    decode_pair(rows)?
        .require_legacy_compatible()
        .map_err(|_| {
            StoreError::Malformed("billing authority execution protocol is unsupported".into())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::billing_authority::{BillingEpoch, BillingMode};
    use mongodb::bson::Bson;

    #[test]
    fn authority_pair_preserves_types_identity_and_order_independence() {
        let floor = doc! {
            "minimum_reader":1_i64, "protocol":"billing-authority-v1",
            "document_schema_version":2_i64, "_id":"billing-authority-floor-v1",
        };
        let state = doc! {
            "_id":"billing-authority-state-v1", "document_schema_version":2_i64,
            "protocol":"billing-authority-v1", "revision":3_i64, "epoch":11_i64, "mode":"nyxid",
        };
        let retained = AuthorityObservation::Retained {
            epoch: BillingEpoch::try_from(11).unwrap(),
            mode: BillingMode::External,
        };
        assert_eq!(decode_pair(vec![floor.clone(), state.clone()]).unwrap(), retained);
        assert_eq!(decode_pair(vec![state.clone(), floor.clone()]).unwrap(), retained);
        assert_eq!(decode_pair(Vec::new()).unwrap(), AuthorityObservation::Absent);
        let mut extra_field = floor.clone();
        extra_field.insert("extra", true);
        let mut wrong_type = floor.clone();
        wrong_type.insert("minimum_reader", Bson::Int32(1));
        let mut suspended = state.clone();
        suspended.insert("revision", 0_i64);
        for rows in [vec![floor.clone()], vec![state.clone(), state.clone()],
            vec![extra_field, state.clone()], vec![wrong_type, state], vec![floor, suspended]] {
            assert!(matches!(decode_pair(rows), Err(StoreError::Malformed(message))
                if message == "billing authority records are incomplete or unsupported"));
        }
    }
}
