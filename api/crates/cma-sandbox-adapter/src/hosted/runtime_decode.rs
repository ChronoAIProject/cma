//! Borrow admitted values without copying untrusted fields into Serde diagnostics.

use std::fmt;

use serde::de::value::{
    BorrowedStrDeserializer, MapAccessDeserializer, MapDeserializer, SeqDeserializer,
};
use serde::de::{DeserializeOwned, IntoDeserializer, Visitor};
use serde::{forward_to_deserialize_any, Deserializer};
use serde_json::Value;

use super::runtime_decode_policy::{
    runtime_decode_route, runtime_enum_visit, runtime_number_visit, DecodeRoute, EnumInput,
    EnumVisit, NumberVisit,
};

#[derive(Debug)]
pub enum Error {
    Legacy(serde_json::Error),
    Bounded,
}

impl fmt::Display for Error {
    // formal: blocked — Render the original legacy error or constant bounded diagnostic. | Serde error and formatter | Choose from the actual error variant and preserve the exact diagnostic. | hosted_runtime_decode::runtime_decoder_keeps_the_exact_error_mode
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Legacy(error) => fmt::Display::fmt(error, output),
            Self::Bounded => output.write_str("runtime value does not match the supported schema"),
        }
    }
}

impl std::error::Error for Error {}

impl serde::de::Error for Error {
    // formal: no decision — Return the bounded error without formatting its input.
    fn custom<T: fmt::Display>(_: T) -> Self {
        // Do not format the supplied value: it may contain the entire frame.
        Self::Bounded
    }
}

// formal: blocked — Decode the original value through the proved diagnostic route. | Serde deserialization | Apply runtime_decode_route to the actual bounded flag before selecting the same visitor. | hosted_runtime_decode::runtime_decoder_keeps_the_exact_error_mode
pub fn decode<T: DeserializeOwned>(value: &Value, bounded: bool) -> Result<T, Error> {
    match runtime_decode_route(bounded) {
        DecodeRoute::Bounded => T::deserialize(Borrowed(value)),
        DecodeRoute::Legacy => T::deserialize(value).map_err(Error::Legacy),
    }
}

#[derive(Clone, Copy)]
struct Borrowed<'de>(&'de Value);

impl<'de> IntoDeserializer<'de, Error> for Borrowed<'de> {
    type Deserializer = Self;
    // formal: no decision — Return the original borrowed deserializer.
    fn into_deserializer(self) -> Self {
        self
    }
}

impl<'de> Deserializer<'de> for Borrowed<'de> {
    type Error = Error;

    // formal: blocked — Visit the original Serde JSON value by its actual variant. | Serde JSON Value and Visitor | Forward the original field or iterator and use runtime_number_visit for numeric priority. | hosted_runtime_decode::runtime_decoder_preserves_visits_and_payloads
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.0 {
            Value::Null => visitor.visit_unit(),
            Value::Bool(value) => visitor.visit_bool(*value),
            Value::Number(value) => match runtime_number_visit(value.as_u64(), value.as_i64()) {
                NumberVisit::Unsigned(value) => visitor.visit_u64(value),
                NumberVisit::Signed(value) => visitor.visit_i64(value),
                NumberVisit::Float => visitor.visit_f64(value.as_f64().ok_or(Error::Bounded)?),
            },
            Value::String(value) => visitor.visit_borrowed_str(value),
            Value::Array(values) => {
                SeqDeserializer::new(values.iter().map(Borrowed)).deserialize_any(visitor)
            }
            Value::Object(values) => {
                MapDeserializer::new(values.iter().map(|(key, value)| {
                    (BorrowedStrDeserializer::new(key.as_str()), Borrowed(value))
                }))
                .deserialize_any(visitor)
            }
        }
    }

    // formal: blocked — Pass through the original borrowed Serde string. | Serde JSON Value and Visitor | Report the bounded error when the value has a different tag. | hosted_runtime_decode::runtime_decoder_preserves_visits_and_payloads
    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.0 {
            Value::String(value) => visitor.visit_borrowed_str(value),
            _ => Err(Error::Bounded),
        }
    }

    // formal: blocked — Apply the same borrowed string decoder. | Serde Visitor | Forward the exact visitor and value to deserialize_str. | hosted_runtime_decode::runtime_decoder_preserves_visits_and_payloads
    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_str(visitor)
    }

    // formal: blocked — Apply the same borrowed string decoder to a key. | Serde Visitor | Forward the exact visitor and value to deserialize_str. | hosted_runtime_decode::runtime_decoder_preserves_visits_and_payloads
    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_str(visitor)
    }

    // formal: blocked — Preserve the original null and present options. | Serde JSON Value and Visitor | Deliver None for null and the identical borrowed value for Some. | hosted_runtime_decode::runtime_decoder_preserves_visits_and_payloads
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.0 {
            Value::Null => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    // formal: blocked — Hand the original value to its Serde newtype visitor. | Serde Visitor | Preserve the wrapped input. | hosted_runtime_decode::runtime_decoder_preserves_visits_and_payloads
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_newtype_struct(self)
    }

    // formal: blocked — Visit the exact tag name or the original one-entry object. | Serde JSON Value and Visitor | Apply runtime_enum_visit to the actual tag shape before handing the original value to Serde. | hosted_runtime_decode::runtime_decoder_requires_one_external_tag
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        let input = match self.0 {
            Value::String(value) => EnumInput::Name(value.as_str()),
            Value::Object(values) => EnumInput::Object(values, values.len()),
            _ => EnumInput::Other,
        };
        match runtime_enum_visit(input) {
            EnumVisit::Name(value) => {
                BorrowedStrDeserializer::new(value).deserialize_enum(name, variants, visitor)
            }
            EnumVisit::Object(values) => {
                let map = MapDeserializer::new(values.iter().map(|(key, value)| {
                    (BorrowedStrDeserializer::new(key.as_str()), Borrowed(value))
                }));
                MapAccessDeserializer::new(map).deserialize_enum(name, variants, visitor)
            }
            EnumVisit::Invalid => Err(Error::Bounded),
        }
    }

    // formal: blocked — Consume an ignored field through the original Serde visitor. | Serde Visitor | Forward the original unit indication. | hosted_runtime_decode::runtime_decoder_preserves_visits_and_payloads
    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_unit()
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char bytes byte_buf
        unit unit_struct seq tuple tuple_struct map struct
    }
}
