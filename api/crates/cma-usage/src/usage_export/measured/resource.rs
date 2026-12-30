use super::super::{
    measured_preparation_rules::Generation,
    measured_resource_rules::{measured_resource_incarnation, MeasuredResourceCoordinates},
    records::ResourceSnapshot,
};
use crate::{
    completeness_contract::{Dimension, Resource},
    sandbox_metrics::BindingKind,
};

// formal: blocked — Runtime generation uses Rust integer-to-String formatting. measured_resource_incarnation proves the selected identity. | measured_usage::measured_contribution_resource_preserves_incarnation
pub fn contribution_resource(
    snapshot: &ResourceSnapshot,
    dimension: Dimension,
) -> (BindingKind, Option<Resource>) {
    let selected = measured_resource_incarnation(
        dimension,
        MeasuredResourceCoordinates {
            runtime_id: snapshot.runtime_id.as_deref(),
            runtime_generation: snapshot.runtime_generation,
            home_id: snapshot.home_id.as_deref(),
            home_generation: snapshot.home_generation.as_deref(),
        },
    );
    match selected.generation {
        Generation::Runtime(generation) => (
            BindingKind::Compute,
            selected
                .id
                .zip(generation)
                .map(|(id, generation)| Resource {
                    id: id.to_owned(),
                    generation: generation.to_string(),
                }),
        ),
        Generation::Home(generation) => (
            BindingKind::Home,
            selected
                .id
                .zip(generation)
                .map(|(id, generation)| Resource {
                    id: id.to_owned(),
                    generation: generation.to_owned(),
                }),
        ),
    }
}

pub use super::super::measured_resource_rules::measured_resource_matches;
