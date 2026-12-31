//! Bound JSON topology before the V1 decoder allocates receipt/request trees.
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};

use super::{capacity_at_least, invalid};
use crate::failure::Result;
use cma_runtime::ledger_import_json::{
    JsonAdmission, json_admission, json_node_charge, json_node_quota,
};

// formal: core — Apply the proved quota and decoder precedence before checking native end-of-input. | ledger_import_json::json_admission
pub(crate) fn check(bytes: &[u8]) -> Result<()> {
    let mut remaining = json_node_quota();
    let mut decoder = serde_json::Deserializer::from_slice(bytes);
    let result = Nodes {
        remaining: &mut remaining,
    }
    .deserialize(&mut decoder);
    match json_admission(remaining, result) {
        JsonAdmission::Capacity(at_least) => Err(capacity_at_least("json_nodes", at_least)),
        JsonAdmission::Invalid => Err(invalid()),
        JsonAdmission::CheckEnd => decoder.end().map_err(|_| invalid()),
    }
}

struct Nodes<'a> {
    remaining: &'a mut Option<usize>,
}
impl Nodes<'_> {
    // formal: no decision — Reborrow the same quota for the next Serde seed.
    fn next(&mut self) -> Nodes<'_> {
        Nodes {
            remaining: self.remaining,
        }
    }
}

impl<'de> DeserializeSeed<'de> for Nodes<'_> {
    type Value = ();

    // formal: core — Ask Serde for a value only after charging one JSON node. | ledger_import_json::json_node_charge
    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        decoder: D,
    ) -> std::result::Result<(), D::Error> {
        *self.remaining = json_node_charge(*self.remaining);
        if self.remaining.is_none() {
            return Err(serde::de::Error::custom("inventory JSON budget"));
        }
        decoder.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Nodes<'_> {
    type Value = ();
    // formal: no decision — Write the static Serde expectation.
    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("bounded JSON")
    }
    // formal: no decision — Accept the Serde scalar whose node has already been charged.
    fn visit_bool<E: serde::de::Error>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    // formal: no decision — Accept the Serde scalar whose node has already been charged.
    fn visit_i64<E: serde::de::Error>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    // formal: no decision — Accept the Serde scalar whose node has already been charged.
    fn visit_u64<E: serde::de::Error>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    // formal: no decision — Accept the Serde scalar whose node has already been charged.
    fn visit_f64<E: serde::de::Error>(self, _: f64) -> std::result::Result<(), E> {
        Ok(())
    }
    // formal: no decision — Accept the Serde scalar whose node has already been charged.
    fn visit_str<E: serde::de::Error>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    // formal: no decision — Accept the Serde scalar whose node has already been charged.
    fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    // formal: core — Ask Serde for each next element using the same charged seed. | ledger_import_json::json_node_charge
    fn visit_seq<A: SeqAccess<'de>>(
        mut self,
        mut sequence: A,
    ) -> std::result::Result<(), A::Error> {
        while sequence.next_element_seed(self.next())?.is_some() {}
        Ok(())
    }
    // formal: core — Ask Serde for a value after each key, charging both through the same seed. | ledger_import_json::json_node_charge
    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> std::result::Result<(), A::Error> {
        while map.next_key_seed(self.next())?.is_some() {
            map.next_value_seed(self.next())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn json_node_quota_counts_containers_keys_and_values() {
        let mut object = serde_json::Map::new();
        for index in 0..2047 {
            object.insert(format!("k{index}"), serde_json::Value::Null);
        }
        // One map node, 2,047 keys and 2,047 values, and one enclosing sequence.
        let exact = serde_json::to_vec(&[serde_json::Value::Object(object.clone())]).unwrap();
        check(&exact).unwrap();
        object.insert("extra".into(), serde_json::Value::Null);
        let large = serde_json::to_vec(&[serde_json::Value::Object(object)]).unwrap();
        let refusal = check(&large).unwrap_err();
        assert_eq!(refusal.code, "mutation_ledger_migration_capacity");
        assert!(refusal.detail.ends_with("json_nodes_at_least=4097"));
    }

    #[test]
    fn json_trailing_data_and_invalid_input_keep_their_original_refusal() {
        for input in [b"{} {}".as_slice(), b"{"] {
            assert_eq!(
                check(input).unwrap_err().code,
                "mutation_ledger_migration_invalid",
            );
        }
    }
}
