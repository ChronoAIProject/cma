//! Read the stored name of an enum in the form that a derived Serde reader accepts.

use std::fmt;

use serde::{
    de::{EnumAccess, VariantAccess, Visitor},
    Deserializer,
};

struct VariantName;

impl<'de> Visitor<'de> for VariantName {
    type Value = String;

    // formal: blocked — Name the expected form in a decode error. | Serde | The formatter belongs to the library. | stored_enum::stored_names_keep_both_forms_of_the_derived_reader
    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("the name of a unit variant")
    }

    // formal: blocked — Read the name of one unit variant. | Serde | The format decides the accepted forms. BSON gives a text or a document with the name as its only key. | stored_enum::stored_names_keep_both_forms_of_the_derived_reader
    fn visit_enum<A: EnumAccess<'de>>(self, source: A) -> Result<String, A::Error> {
        let (name, content) = source.variant()?;
        content.unit_variant()?;
        Ok(name)
    }
}

// formal: blocked — Ask the format for an enum. | Serde | The format gives the name. The caller's rule decides which names are known. | stored_enum::stored_names_keep_both_forms_of_the_derived_reader
pub(crate) fn variant_name<'de, D: Deserializer<'de>>(source: D) -> Result<String, D::Error> {
    source.deserialize_enum("stored name", &[], VariantName)
}
