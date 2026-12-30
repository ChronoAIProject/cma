use cma_usage::*;
use vstd::prelude::*;

verus! {

pub fn check_binding_bounds(from: u64, until: Option<u64>, observed: u64, cutoff: u64) {
    let bounded = binding_bounds(from, until, observed, cutoff);
    assert(bounded.from == from && bounded.to >= from);
    let open = binding_bounds(5, None, 9, 10);
    assert(open.from == 5 && open.to == 9); // checks binding_bounds_rule as binding_bounds with check_binding_bounds in sandbox_metrics::tests::shared_volume_is_counted_once_and_conflicting_attachments_are_refused
    let ended = binding_bounds(5, Some(8), 6, 7);
    assert(ended.from == 5 && ended.to == 7);
    let expired = binding_bounds(5, None, 4, 10);
    assert(expired.from == expired.to);
}

pub fn check_binding_resolution(id: &String, other_id: &String)
    requires id@ != other_id@
{
    let binding = BindingIdentity {
        id,
        physical_key: "cluster:namespace:pod:uid".to_string(),
        proof_range: Range { from: 3, to: 10 },
        verified: true,
    };
    let window = Range { from: 4, to: 9 };
    let mut candidates = Vec::new();
    let mut seen = Vec::new();
    let included = binding_resolution(&binding, candidates.as_slice(), window, &mut seen);
    assert(match included { BindingDecision::Include(support) => support.from == 4 && support.to == 9, _ => false });
    assert(seen@ == seq![id]); // checks binding_resolution_rule as binding_resolution with check_binding_resolution in sandbox_metrics::tests::shared_volume_is_counted_once_and_conflicting_attachments_are_refused
    assert(seen@[0]@ == id@);
    let repeated = binding_resolution(&binding, candidates.as_slice(), window, &mut seen);
    assert(repeated is Skip);
    assert(seen@ == seq![id]);

    candidates.push(BindingIdentity {
        id: other_id,
        physical_key: binding.physical_key.clone(),
        proof_range: Range { from: 8, to: 11 },
        verified: false,
    });
    assert(candidates@[0].id@ != binding.id@);
    assert(candidates@[0].physical_key@ == binding.physical_key@);
    let conflict = binding_resolution(&binding, candidates.as_slice(), window, &mut seen);
    assert(conflict is Conflict);
    assert(seen@ == seq![id]);
    let mut fresh = Vec::new();
    let adjacent = binding_resolution(&binding, candidates.as_slice(), Range { from: 4, to: 8 }, &mut fresh);
    assert(match adjacent { BindingDecision::Include(support) => support.to == 8, _ => false });
    assert(fresh@ == seq![id]);

    let inactive = BindingIdentity {
        id: other_id,
        physical_key: binding.physical_key.clone(),
        proof_range: Range { from: 3, to: 10 },
        verified: false,
    };
    let skipped = binding_resolution(&inactive, candidates.as_slice(), window, &mut fresh);
    assert(skipped is Skip);
    assert(fresh@ == seq![id]);
}

pub fn check_series_plan(volume: &String, pod: &String, cluster: &String, namespace: &String) {
    let home = series_plan(true, volume, Some(pod), cluster, namespace);
    assert(home.primary.identity.role == SeriesRole::VolumeUsed && home.primary.identity.name == Some(volume) && home.primary.mode == IntegrationMode::Gauge && home.second.is_none()); // checks series_plan_rule as series_plan with check_series_plan in sandbox_metrics::tests::duplicate_capacity_is_rejected_only_after_a_primary_match
    let compute = series_plan(false, volume, None, cluster, namespace);
    assert(compute.primary.identity.role == SeriesRole::CpuCounter && compute.primary.identity.name.is_none());
    assert(compute.primary.mode == IntegrationMode::Counter);
    assert(compute.second is Some && compute.second.unwrap().identity.role == SeriesRole::WorkingSet
        && compute.second.unwrap().mode == IntegrationMode::Gauge);
    assert(compute.capacity.role == SeriesRole::VolumeCapacity && compute.capacity.name == Some(volume));
    assert(compute.capacity.cluster == Some(cluster) && compute.capacity.namespace == Some(namespace));
}

pub fn check_series_selection(name: &String, cluster: &String, namespace: &String) {
    let expected = SeriesIdentity {
        role: SeriesRole::WorkingSet,
        name: Some(name),
        cluster: Some(cluster),
        namespace: Some(namespace),
    };
    let mut candidates = Vec::new();
    candidates.push(SeriesIdentity { role: SeriesRole::CpuCounter, ..expected });
    candidates.push(SeriesIdentity { namespace: None, ..expected });
    let missing = series_selection(expected, candidates.as_slice());
    assert(missing is Missing);
    candidates.push(expected);
    assert(candidates@[2] == expected);
    let unique = series_selection(expected, candidates.as_slice());
    assert(match unique { SeriesSelection::Unique(index) => index == 2, _ => false }); // checks series_selection_rule as series_selection with check_series_selection in sandbox_metrics::tests::duplicate_capacity_is_rejected_only_after_a_primary_match
    candidates.push(expected);
    assert(candidates@[2] == expected && candidates@[3] == expected);
    let duplicate = series_selection(expected, candidates.as_slice());
    assert(duplicate is Ambiguous);
}

}
