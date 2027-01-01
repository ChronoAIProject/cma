//! Validate JSON structure without constructing an owned Value tree.

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};

const MAX_NODES: usize = 8192;
const MAX_DEPTH: usize = 64;
const MAX_BYTES: usize = 4 * 1024 * 1024;

pub use super::output_json_budget_policy::Refusal;
use super::output_json_budget_policy::{
    output_json_depth_allowed, output_json_key_allowed, output_json_node_remaining,
    output_json_payload_allowed,
};

// formal: no decision — Forward the checked borrowed parser and discard its shape.
pub fn validate(payload: &[u8]) -> Result<(), Refusal> {
    inspect(payload).map(|_| ())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub nodes: usize,
}

// formal: no decision — Supply the original three limits to the borrowed parser.
pub fn inspect(payload: &[u8]) -> Result<Shape, Refusal> {
    inspect_with_limits(payload, MAX_BYTES, MAX_NODES, MAX_DEPTH)
}

#[cfg(test)]
fn validate_with_limits(
    payload: &[u8],
    max_bytes: usize,
    max_nodes: usize,
    max_depth: usize,
) -> Result<(), Refusal> {
    inspect_with_limits(payload, max_bytes, max_nodes, max_depth).map(|_| ())
}

// formal: blocked — Check the original borrowed JSON payload without retaining a tree. | Serde parser and exact end-of-input | Apply the checked byte bound before constructing the walker and preserve its typed refusal. | hosted::output_json_budget::tests::nodes_include_every_key_value_and_container_at_the_exact_boundary
fn inspect_with_limits(
    payload: &[u8],
    max_bytes: usize,
    max_nodes: usize,
    max_depth: usize,
) -> Result<Shape, Refusal> {
    if !output_json_payload_allowed(payload.len(), max_bytes) {
        return Err(Refusal::Bytes);
    }
    let mut budget = Budget {
        remaining: max_nodes,
        max_depth,
        refusal: None,
    };
    let mut decoder = serde_json::Deserializer::from_slice(payload);
    let result = Node {
        budget: &mut budget,
        depth: 0,
    }
    .deserialize(&mut decoder);
    match result.and_then(|()| decoder.end()) {
        Ok(()) => Ok(Shape {
            nodes: max_nodes - budget.remaining,
        }),
        Err(_) => Err(budget.refusal.unwrap_or(Refusal::InvalidJson)),
    }
}

struct Budget {
    remaining: usize,
    max_depth: usize,
    refusal: Option<Refusal>,
}

impl Budget {
    // formal: no decision — Retain the typed first walker refusal for the original parser error.
    fn refuse<E: de::Error>(&mut self, refusal: Refusal) -> E {
        self.refusal = Some(refusal);
        E::custom("runtime output JSON structure limit")
    }

    // formal: blocked — Consume exactly one available node. | Serde visitor error | Use the checked decrement before recording an exhausted node budget. | hosted::output_json_budget::tests::shallow_amplification_is_rejected_before_owned_decoding
    fn node<E: de::Error>(&mut self) -> Result<(), E> {
        let Some(remaining) = output_json_node_remaining(self.remaining) else {
            return Err(self.refuse(Refusal::Nodes));
        };
        self.remaining = remaining;
        Ok(())
    }

    // formal: blocked — Check the requested nesting depth. | Serde visitor error | Use the original checked depth comparison and preserve its typed refusal. | hosted::output_json_budget::tests::container_depth_is_bounded_below_the_parser_recursion_limit
    fn container<E: de::Error>(&mut self, depth: usize) -> Result<(), E> {
        if !output_json_depth_allowed(depth, self.max_depth) {
            return Err(self.refuse(Refusal::Depth));
        }
        Ok(())
    }
}

struct Node<'a> {
    budget: &'a mut Budget,
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for Node<'_> {
    type Value = ();

    // formal: blocked — Visit every actual JSON node and key. | Serde DeserializeSeed | Debit the checked node allowance before allowing the decoder to consume its next value. | hosted::output_json_budget::tests::duplicate_keys_cannot_bypass_the_structural_budget
    fn deserialize<D: de::Deserializer<'de>>(self, decoder: D) -> Result<(), D::Error> {
        self.budget.node()?;
        decoder.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Node<'_> {
    type Value = ();

    // formal: no decision — Forward the fixed Serde visitor behavior after the node charge.
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a bounded JSON value")
    }

    // formal: no decision — Forward the fixed Serde visitor behavior after the node charge.
    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }
    // formal: no decision — Forward the fixed Serde visitor behavior after the node charge.
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    // formal: no decision — Forward the fixed Serde visitor behavior after the node charge.
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    // formal: no decision — Forward the fixed Serde visitor behavior after the node charge.
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    // formal: no decision — Forward the fixed Serde visitor behavior after the node charge.
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    // formal: no decision — Accept the already charged scalar string.
    fn visit_str<E: de::Error>(self, _: &str) -> Result<(), E> {
        Ok(())
    }

    // formal: blocked — Visit the complete array at the checked depth. | Serde sequence cursor | Apply the depth check before visiting each original element and debit each node. | hosted::output_json_budget::tests::nodes_include_every_key_value_and_container_at_the_exact_boundary
    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<(), A::Error> {
        let depth = self.depth + 1;
        self.budget.container(depth)?;
        while sequence
            .next_element_seed(Node {
                budget: &mut *self.budget,
                depth,
            })?
            .is_some()
        {}
        Ok(())
    }

    // formal: blocked — Visit every map key and value at the checked depth. | Serde map cursor | Apply the depth check before visiting each original key and value including duplicates. | hosted::output_json_budget::tests::duplicate_keys_cannot_bypass_the_structural_budget
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let depth = self.depth + 1;
        self.budget.container(depth)?;
        while map
            .next_key_seed(Key {
                budget: &mut *self.budget,
            })?
            .is_some()
        {
            map.next_value_seed(Node {
                budget: &mut *self.budget,
                depth,
            })?;
        }
        Ok(())
    }
}

struct Key<'a> {
    budget: &'a mut Budget,
}

impl<'de> DeserializeSeed<'de> for Key<'_> {
    type Value = ();

    // formal: blocked — Visit every actual JSON node and key. | Serde DeserializeSeed | Debit the checked node allowance before allowing the decoder to consume its next value. | hosted::output_json_budget::tests::duplicate_keys_cannot_bypass_the_structural_budget
    fn deserialize<D: de::Deserializer<'de>>(self, decoder: D) -> Result<(), D::Error> {
        self.budget.node()?;
        decoder.deserialize_str(KeyVisitor {
            budget: self.budget,
        })
    }
}

struct KeyVisitor<'a> {
    budget: &'a mut Budget,
}
impl Visitor<'_> for KeyVisitor<'_> {
    type Value = ();
    // formal: no decision — Forward the fixed Serde visitor behavior after the node charge.
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON object key")
    }
    // formal: blocked — Refuse only the exact two reserved parser keys. | Serde decoded key | Apply the checked key decision to the actual decoded string before consuming any embedded parser value. | hosted::output_json_budget::tests::embedded_parser_keys_cannot_bypass_the_opt_in_structural_budget
    fn visit_str<E: de::Error>(self, key: &str) -> Result<(), E> {
        // Value's raw_value/arbitrary_precision deserializers interpret these
        // keys as nested parsers. Refuse before they can bypass this node count.
        if !output_json_key_allowed(key) {
            return Err(self.budget.refuse(Refusal::PrivateKey));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "output_json_budget_tests.rs"]
mod tests;
