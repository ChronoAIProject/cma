use cma_core_store::agent_capacity_recovery::carrier_nullable::{
    recovery_carrier_nullable, NullableField,
};
use mongodb::bson::{doc, Bson};

#[test]
fn nullable_values_keep_explicit_null_only() {
    let row = doc! {"null": null, "turn": 41_i64, "wrong_type": 41_i32};
    for (field, expected) in [
        ("null", Ok(None)),
        ("turn", Ok(Some(41))),
        ("wrong_type", Err(())),
        ("absent", Err(())),
    ] {
        let typed = match row.get(field) {
            Some(Bson::Null) => NullableField::Null,
            value => value
                .and_then(Bson::as_i64)
                .map_or(NullableField::Invalid, NullableField::Value),
        };
        assert_eq!(recovery_carrier_nullable(typed), expected);
    }
}
