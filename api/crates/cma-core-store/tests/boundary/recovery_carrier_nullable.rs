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

#[test]
fn runtime_optional_allows_only_omission_or_an_exact_typed_value() {
    use cma_core_store::agent_capacity_recovery::carrier_nullable::recovery_carrier_omittable;

    let row =
        doc! {"boot_id": "boot-a", "explicit_null": null, "generation": 7_i64, "wrong_type": 7_i32};
    assert_eq!(
        recovery_carrier_omittable(row.get("omitted").map(Bson::as_str)),
        Ok(None)
    );
    assert_eq!(
        recovery_carrier_omittable(row.get("boot_id").map(Bson::as_str)),
        Ok(Some("boot-a"))
    );
    assert_eq!(
        recovery_carrier_omittable(row.get("explicit_null").map(Bson::as_str)),
        Err(())
    );
    assert_eq!(
        recovery_carrier_omittable(row.get("generation").map(Bson::as_i64)),
        Ok(Some(7))
    );
    assert_eq!(
        recovery_carrier_omittable(row.get("wrong_type").map(Bson::as_i64)),
        Err(())
    );
}
