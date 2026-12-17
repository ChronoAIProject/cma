use ring::digest::{digest, SHA256};
use serde::Serialize;

pub(in crate::turns::routed) trait IdentifierPart: Serialize {
    const HAS_OBJECTS: bool = false;
}
macro_rules! scalar {
    ($($ty:ty),+ $(,)?) => { $(impl IdentifierPart for $ty {})+ };
}
scalar!(
    str,
    String,
    u8,
    u64,
    usize,
    i64,
    cmaeg_core::ids::ChannelId,
    cmaeg_core::ids::RecordId,
    cmaeg_core::ids::EventId,
    cmaeg_core::ids::ConsumerId
);
impl<T: IdentifierPart + ?Sized> IdentifierPart for &T {
    const HAS_OBJECTS: bool = T::HAS_OBJECTS;
}
impl<T: IdentifierPart> IdentifierPart for Option<T> {
    const HAS_OBJECTS: bool = T::HAS_OBJECTS;
}
macro_rules! tuple {
    ($($name:ident),+) => {
        impl<$($name: IdentifierPart),+> IdentifierPart for ($($name,)+) {
            const HAS_OBJECTS: bool = false $(|| $name::HAS_OBJECTS)+;
        }
    };
}
tuple!(A, B);
tuple!(A, B, C);
tuple!(A, B, C, D);
tuple!(A, B, C, D, E);
tuple!(A, B, C, D, E, F);

#[cfg(test)]
impl IdentifierPart for serde_json::Value {
    const HAS_OBJECTS: bool = true;
}

pub(in crate::turns::routed) fn identifier<T: IdentifierPart>(value: &T) -> String {
    let scoped = ("ordinary-route-execution-body-v1", value);
    let encoded = if T::HAS_OBJECTS {
        super::bytes(&scoped).unwrap()
    } else {
        serde_json::to_vec(&scoped).unwrap()
    };
    let digest = digest(&SHA256, &encoded);
    let mut id: [u8; 16] = digest.as_ref()[..16].try_into().unwrap();
    id[6] = (id[6] & 0x0f) | 0x40;
    id[8] = (id[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(id).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nested_value_identifiers_keep_canonical_bytes_through_references_and_options() {
        let value = json!({"z": 1, "a": {"d": 2, "b": 3}});
        assert_eq!(
            identifier(&(Some(&value), "suffix")),
            identifier(&json!([{"a": {"b": 3, "d": 2}, "z": 1}, "suffix"]))
        );
    }
}
