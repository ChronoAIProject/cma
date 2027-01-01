use cma_sandbox_adapter::home_export_observation_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_export_observation_transition(previous: ExportLifecycle, observed: ExportLifecycle) {
    let accepted = export_observation_transition(previous, observed);
    assert((previous is Pending ==> accepted) // checks export_observation_transition_rule with home_export_observation_policy::check_export_observation_transition in home_export_observation::exporter_observed_phase_keeps_original_transition_matrix
        && (previous is Exporting ==> (accepted == !(observed is Pending)))
        && (previous is Ready ==> (accepted == (observed is Ready || observed is Failed)))
        && (previous is Failed ==> (accepted == (observed is Failed))));
    let failure = export_observation_transition(ExportLifecycle::Ready, ExportLifecycle::Failed);
    let regression = export_observation_transition(ExportLifecycle::Ready, ExportLifecycle::Exporting);
    let reopening = export_observation_transition(ExportLifecycle::Failed, ExportLifecycle::Ready);
    assert(failure && !regression && !reopening);
}

pub fn check_export_observation_view(phase: ExportLifecycle, bound_volume: Option<&str>) {
    let accepted = export_observation_view_allowed(phase, bound_volume);
    assert(!accepted == (bound_volume is None && (phase is Exporting || phase is Ready))); // checks export_observation_view_rule with home_export_observation_policy::check_export_observation_view in home_export_observation::exporter_active_phase_requires_a_bound_source
    let pending = export_observation_view_allowed(ExportLifecycle::Pending, None);
    let exporting = export_observation_view_allowed(ExportLifecycle::Exporting, None);
    let ready = export_observation_view_allowed(ExportLifecycle::Ready, Some("view"));
    assert(pending && !exporting && ready);
}

pub fn check_export_observation_receipt(expected: ExportObservationReceipt<'_>, observed: ExportObservationReceipt<'_>) {
    let matches = export_observation_receipt_matches(expected, observed);
    assert(!matches == (observed.request_digest@ != expected.request_digest@ // checks export_observation_receipt_rule with home_export_observation_policy::check_export_observation_receipt in home_export_observation::exporter_requires_original_receipt_and_view
        || observed.reference@ != expected.reference@
        || observed.generation@ != expected.generation@));
    proof { reveal_strlit("generation"); reveal_strlit("replacement"); }
    let expected = ExportObservationReceipt { request_digest: "digest", reference: "name", generation: "generation" };
    let exact = export_observation_receipt_matches(expected, expected);
    let replacement = export_observation_receipt_matches(
        expected, ExportObservationReceipt { generation: "replacement", ..expected }
    );
    assert(exact && !replacement);
}

pub fn check_export_creation_route(existing: Option<u64>) {
    let route = export_creation_route(existing);
    let actual = match route {
        ExportCreateRoute::Existing(pod) => Some(pod),
        ExportCreateRoute::Missing => None,
    };
    assert(actual == existing); // checks export_creation_route_rule with home_export_observation_policy::check_export_creation_route in home_export_observation::exporter_schedule_uses_only_the_original_or_recovered_pod
    let absent = export_creation_route::<u64>(None);
    let observed = export_creation_route(Some(71u64));
    let observed_identity = match observed {
        ExportCreateRoute::Existing(pod) => pod,
        ExportCreateRoute::Missing => 0,
    };
    assert(absent is Missing && observed_identity == 71);
}

}
