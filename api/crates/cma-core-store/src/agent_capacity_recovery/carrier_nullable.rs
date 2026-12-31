//! Presence and typed value of a required nullable recovery field.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("carrier_nullable_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NullableField<T> {
    Null,
    Value(T),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_carrier_nullable_rule(field, result)))]
pub fn recovery_carrier_nullable<T>(field: NullableField<T>) -> Result<Option<T>, ()> {
    match field {
        NullableField::Null => Ok(None),
        NullableField::Value(value) => Ok(Some(value)),
        NullableField::Invalid => Err(()),
    }
}

/// An omitted key is optional. A present key must hold the required BSON type.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_carrier_omittable_rule(field, result)))]
pub fn recovery_carrier_omittable<T>(field: Option<Option<T>>) -> Result<Option<T>, ()> {
    match field {
        None => Ok(None),
        Some(Some(value)) => Ok(Some(value)),
        Some(None) => Err(()),
    }
}
