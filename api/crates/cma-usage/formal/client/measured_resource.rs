use cma_usage::{
    completeness_contract::{Dimension, Resource},
    measured_resource_incarnation, measured_resource_matches, Generation,
    MeasuredResourceCoordinates,
};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

fn check_measured_resource_incarnation() {
    let coordinates = MeasuredResourceCoordinates {
        runtime_id: Some("pod"),
        runtime_generation: Some(17),
        home_id: Some("volume"),
        home_generation: Some("g-9"),
    };
    let memory = measured_resource_incarnation(Dimension::Memory, coordinates);
    assert(memory.generation matches Generation::Runtime(Some(17))); // checks measured_resource_incarnation_rule as export_measured_resource_incarnation with check_measured_resource_incarnation in measured_usage::measured_contribution_resource_preserves_incarnation
    assert(memory.id matches Some(id) && id.spec_bytes() == "pod".spec_bytes());
    let no_home = MeasuredResourceCoordinates {
        runtime_id: Some("pod"),
        runtime_generation: Some(17),
        home_id: None,
        home_generation: None,
    };
    let disk = measured_resource_incarnation(Dimension::Disk, no_home);
    assert(disk.id.is_none() && disk.generation matches Generation::Home(None));
}

fn check_measured_resource_matches() {
    let retained = Resource { id: "pod".to_string(), generation: "17".to_string() };
    let changed = Resource { id: "pod".to_string(), generation: "18".to_string() };
    let accepts_changed = measured_resource_matches(Some(&retained), &changed);
    assert(!accepts_changed); // checks measured_resource_matches_rule as export_measured_resource_matches with check_measured_resource_matches in measured_usage::measured_contribution_resource_preserves_incarnation
    let exact = measured_resource_matches(Some(&retained), &retained);
    let absent = measured_resource_matches(None, &changed);
    assert(exact && !absent);
}

}
