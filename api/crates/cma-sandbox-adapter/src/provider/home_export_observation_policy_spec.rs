verus! {

pub open spec fn export_observation_transition_rule(
    previous: ExportLifecycle, observed: ExportLifecycle, accepted: bool,
) -> bool {
    accepted <==> !(observed is Pending && !(previous is Pending)
        || observed is Exporting && (previous is Ready || previous is Failed)
        || observed is Ready && previous is Failed)
}

pub open spec fn export_observation_view_rule(phase: ExportLifecycle, bound_volume: Option<&str>, accepted: bool) -> bool {
    accepted <==> (phase is Exporting || phase is Ready ==> bound_volume is Some)
}

pub open spec fn export_observation_receipt_rule(
    expected: ExportObservationReceipt, observed: ExportObservationReceipt, matches: bool,
) -> bool {
    matches <==> (expected.request_digest@ == observed.request_digest@
        && expected.reference@ == observed.reference@
        && expected.generation@ == observed.generation@)
}

pub open spec fn export_creation_route_rule<T>(existing: Option<T>, route: ExportCreateRoute<T>) -> bool {
    match existing {
        Some(pod) => match route {
            ExportCreateRoute::Existing(out) => out == pod,
            ExportCreateRoute::Missing => false,
        },
        None => route is Missing,
    }
}

}
