use super::measured_preparation_rules::{Generation, Incarnation};
use crate::completeness_contract::{same_resource, Dimension, Resource};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_resource_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredResourceCoordinates<'a> {
    pub runtime_id: Option<&'a str>,
    pub runtime_generation: Option<u64>,
    pub home_id: Option<&'a str>,
    pub home_generation: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_resource_incarnation_rule(dimension, coordinates, result)
))]
pub fn measured_resource_incarnation(
    dimension: Dimension,
    coordinates: MeasuredResourceCoordinates<'_>,
) -> Incarnation<'_> {
    match dimension {
        Dimension::Cpu | Dimension::Memory => Incarnation {
            id: coordinates.runtime_id,
            generation: Generation::Runtime(coordinates.runtime_generation),
        },
        Dimension::Disk => Incarnation {
            id: coordinates.home_id,
            generation: Generation::Home(coordinates.home_generation),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_resource_matches_rule(retained, contribution, result)
))]
pub fn measured_resource_matches(retained: Option<&Resource>, contribution: &Resource) -> bool {
    match retained {
        Some(expected) => same_resource(expected, contribution),
        None => false,
    }
}
