//! Read the two credit-error discriminators without owning an embedded JSON tree.

use crate::acp_credit_evidence::{
    gateway_credit_body_within_bound, gateway_credit_field, gateway_credit_fields_match,
    gateway_credit_parsed, gateway_credit_record_observed, GatewayCreditField, GatewayCreditValue,
};
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::fmt;

// formal: core — Check the whole input byte count before asking Serde for the first value, then require its confirmed discriminators. | acp_credit_evidence::gateway_credit_parsed
pub fn matches(body: &str) -> bool {
    if !gateway_credit_body_within_bound(body.len()) {
        return false;
    }
    // Transport diagnostics may follow the first complete JSON value.
    let parsed = serde_json::Deserializer::from_str(body)
        .into_iter::<CreditError>()
        .next()
        .and_then(Result::ok)
        .map(|value| value.0);
    gateway_credit_parsed(parsed)
}

struct CreditError(bool);

impl<'de> Deserialize<'de> for CreditError {
    // formal: no decision — Delegate the object decode and its error handling to Serde.
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        struct Fields;
        impl<'de> Visitor<'de> for Fields {
            type Value = CreditError;

            // formal: no decision — Give Serde the fixed expectation text.
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a credit error object")
            }

            // formal: core — Consume keys and raw decoded values in Serde order and retain their checked state. | acp_credit_evidence::gateway_credit_record_observed
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut fields = (false, false);
                while let Some(field) = map.next_key::<GatewayCreditField>()? {
                    fields = match field {
                        GatewayCreditField::Error | GatewayCreditField::Code => {
                            map.next_value_seed(Match { field, fields })?
                        }
                        GatewayCreditField::Other => {
                            map.next_value::<Skip>()?;
                            gateway_credit_record_observed(fields, field, GatewayCreditValue::Other)
                        }
                    };
                }
                Ok(CreditError(gateway_credit_fields_match(fields)))
            }
        }
        decoder.deserialize_map(Fields)
    }
}

impl<'de> Deserialize<'de> for GatewayCreditField {
    // formal: no decision — Delegate field name decoding to the Serde identifier visitor.
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        struct Key;
        impl Visitor<'_> for Key {
            type Value = GatewayCreditField;

            // formal: no decision — Give Serde the fixed expectation text.
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an error field name")
            }

            // formal: core — Classify the exact identifier supplied by Serde. | acp_credit_evidence::gateway_credit_field
            fn visit_str<E: serde::de::Error>(self, key: &str) -> Result<GatewayCreditField, E> {
                Ok(gateway_credit_field(key))
            }
        }
        decoder.deserialize_identifier(Key)
    }
}

struct Match {
    field: GatewayCreditField,
    fields: (bool, bool),
}

impl<'de> DeserializeSeed<'de> for Match {
    type Value = (bool, bool);

    // formal: no decision — Delegate value decoding to the Serde visitor carrying the current field state.
    fn deserialize<D: Deserializer<'de>>(self, decoder: D) -> Result<Self::Value, D::Error> {
        decoder.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Match {
    type Value = (bool, bool);

    // formal: no decision — Return a fixed parser expectation.
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an error discriminator")
    }

    // formal: core — Apply the observed value kind to the checked state transition. | acp_credit_evidence::gateway_credit_record_observed
    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(gateway_credit_record_observed(
            self.fields,
            self.field,
            GatewayCreditValue::Text(value),
        ))
    }

    // formal: core — Apply the observed value kind to the checked state transition. | acp_credit_evidence::gateway_credit_record_observed
    fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(gateway_credit_record_observed(
            self.fields,
            self.field,
            GatewayCreditValue::Unsigned(value),
        ))
    }

    // formal: core — Apply the observed value kind to the checked state transition. | acp_credit_evidence::gateway_credit_record_observed
    fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(gateway_credit_record_observed(
            self.fields,
            self.field,
            GatewayCreditValue::Signed(value),
        ))
    }

    // formal: core — Apply the observed value kind to the checked state transition. | acp_credit_evidence::gateway_credit_record_observed
    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(gateway_credit_record_observed(
            self.fields,
            self.field,
            GatewayCreditValue::Other,
        ))
    }

    // formal: core — Apply the observed value kind to the checked state transition. | acp_credit_evidence::gateway_credit_record_observed
    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(gateway_credit_record_observed(
            self.fields,
            self.field,
            GatewayCreditValue::Other,
        ))
    }

    // formal: core — Apply the observed value kind to the checked state transition. | acp_credit_evidence::gateway_credit_record_observed
    fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        Ok(gateway_credit_record_observed(
            self.fields,
            self.field,
            GatewayCreditValue::Other,
        ))
    }

    // formal: core — Apply the observed value kind to the checked state transition. | acp_credit_evidence::gateway_credit_record_observed
    fn visit_seq<S: SeqAccess<'de>>(self, mut values: S) -> Result<Self::Value, S::Error> {
        while values.next_element::<Skip>()?.is_some() {}
        Ok(gateway_credit_record_observed(
            self.fields,
            self.field,
            GatewayCreditValue::Other,
        ))
    }

    // formal: core — Apply the observed value kind to the checked state transition. | acp_credit_evidence::gateway_credit_record_observed
    fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> Result<Self::Value, M::Error> {
        while fields.next_entry::<Skip, Skip>()?.is_some() {}
        Ok(gateway_credit_record_observed(
            self.fields,
            self.field,
            GatewayCreditValue::Other,
        ))
    }
}

// Descend through the normal parser so its recursion limit remains effective.
// serde_json's special IgnoredAny scanner does not use that recursion budget.
struct Skip;

impl<'de> Deserialize<'de> for Skip {
    // formal: no decision — Ask Serde to consume any one value using its own depth budget.
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        decoder.deserialize_any(Skip)
    }
}

impl<'de> Visitor<'de> for Skip {
    type Value = Skip;

    // formal: no decision — Return a fixed parser expectation.
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an ignored JSON value")
    }

    // formal: no decision — Discard this already-decoded scalar.
    fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Skip, E> {
        Ok(Skip)
    }

    // formal: no decision — Discard this already-decoded scalar.
    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Skip, E> {
        Ok(Skip)
    }

    // formal: no decision — Discard this already-decoded scalar.
    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Skip, E> {
        Ok(Skip)
    }

    // formal: no decision — Discard this already-decoded scalar.
    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Skip, E> {
        Ok(Skip)
    }

    // formal: no decision — Discard this already-decoded scalar.
    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Skip, E> {
        Ok(Skip)
    }

    // formal: no decision — Discard this already-decoded scalar.
    fn visit_unit<E: serde::de::Error>(self) -> Result<Skip, E> {
        Ok(Skip)
    }

    // formal: no decision — Consume and discard each child until Serde reports end or error.
    fn visit_seq<S: SeqAccess<'de>>(self, mut values: S) -> Result<Skip, S::Error> {
        while values.next_element::<Skip>()?.is_some() {}
        Ok(Skip)
    }

    // formal: no decision — Consume and discard each child until Serde reports end or error.
    fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> Result<Skip, M::Error> {
        while fields.next_entry::<Skip, Skip>()?.is_some() {}
        Ok(Skip)
    }
}
