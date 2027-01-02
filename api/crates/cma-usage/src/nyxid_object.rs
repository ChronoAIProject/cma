//! Preserve the wire shape of typed NyxID objects and their nested records.

use serde::de::{value::MapAccessDeserializer, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::{fmt, marker::PhantomData};

/// Serde's ordinary struct decoder accepts positionally encoded sequences.
/// Request a map first, then let the typed decoder inspect each original key.
pub struct NyxIdObject<T>(pub T);

struct ObjectVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
    type Value = NyxIdObject<T>;

    // formal: blocked — Describe the expected JSON representation. | Serde and std::fmt::Formatter | The formatter belongs to the library. | nyxid_object_keeps_named_fields_and_rejects_arrays_and_duplicates
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a NyxID JSON object")
    }

    // formal: blocked — Forward all original keys to the typed decoder without collecting them into a map. | Serde MapAccessDeserializer | Forward all original keys to the typed decoder without collecting them into a map. | nyxid_object_keeps_named_fields_and_rejects_arrays_and_duplicates
    fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
        T::deserialize(MapAccessDeserializer::new(map)).map(NyxIdObject)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for NyxIdObject<T> {
    // formal: blocked — Accept only a map at the record boundary. | Serde Deserializer::deserialize_map | Accept only a map at the record boundary. | nyxid_object_keeps_named_fields_and_rejects_arrays_and_duplicates
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        decoder.deserialize_map(ObjectVisitor(PhantomData))
    }
}
