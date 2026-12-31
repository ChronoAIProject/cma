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

}
