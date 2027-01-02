//! Read and bind the retained allocated usage producer identity.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_producer_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProducerBindStep {
    Keep,
    Insert,
    ReadBack,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_bind_steps_rule(existing, result@)))]
pub fn producer_bind_steps(existing: bool) -> [ProducerBindStep; 2] {
    let first = if existing {
        ProducerBindStep::Keep
    } else {
        ProducerBindStep::Insert
    };
    [first, ProducerBindStep::ReadBack]
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_insert_outcome_rule(error, duplicate, result)))]
pub fn producer_insert_outcome<E>(error: E, duplicate: bool) -> Result<(), E> {
    if duplicate {
        Ok(())
    } else {
        Err(error)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProducerRecord<'a> {
    pub version: i64,
    pub destination: &'a str,
    pub forbidden: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures producer_readback_rule(&stored, destination, result)))]
pub fn producer_readback(stored: ProducerRecord<'_>, destination: &str) -> Option<bool> {
    if stored.version == 1 && stored.destination == destination {
        Some(stored.forbidden)
    } else {
        None
    }
}
