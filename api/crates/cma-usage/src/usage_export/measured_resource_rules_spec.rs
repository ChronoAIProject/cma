use crate::completeness_contract::resource_same;

verus! {

pub open spec fn measured_resource_incarnation_rule(
    dimension: Dimension, coordinates: MeasuredResourceCoordinates<'_>, selected: Incarnation<'_>,
) -> bool {
    match selected.generation {
        Generation::Runtime(generation) => {
            &&& !(dimension is Disk)
            &&& selected.id == coordinates.runtime_id
            &&& generation == coordinates.runtime_generation
        }
        Generation::Home(generation) => {
            &&& dimension is Disk
            &&& selected.id == coordinates.home_id
            &&& generation == coordinates.home_generation
        }
    }
}

pub open spec fn measured_resource_matches_rule(retained: Option<&Resource>, contribution: &Resource, same: bool) -> bool {
    same <==> (retained matches Some(expected) && resource_same(expected, contribution))
}

}
