//! Decode a supplied settings field before applying the pure patch rules.

use crate::money_rules::{decoded_patch_field, PatchField};
use serde::{Deserialize, Deserializer};

impl<'de, T: Deserialize<'de>> Deserialize<'de> for PatchField<T> {
    // formal: core — Decode the present field via Serde, then preserve the distinction between explicit null and a value. | money_rules::decoded_patch_field
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(decoded_patch_field(Option::<T>::deserialize(deserializer)?))
    }
}
