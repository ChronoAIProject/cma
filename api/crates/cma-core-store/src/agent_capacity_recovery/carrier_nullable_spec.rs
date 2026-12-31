verus! {

pub open spec fn recovery_carrier_nullable_rule<T>(
    field: NullableField<T>, result: Result<Option<T>, ()>,
) -> bool {
    match field {
        NullableField::Null => result == Ok(None),
        NullableField::Value(value) => result == Ok(Some(value)),
        NullableField::Invalid => result == Err(()),
    }
}

pub open spec fn recovery_carrier_omittable_rule<T>(
    field: Option<Option<T>>, result: Result<Option<T>, ()>,
) -> bool {
    match field {
        None => result == Ok(None),
        Some(Some(value)) => result == Ok(Some(value)),
        Some(None) => result == Err(()),
    }
}

}
