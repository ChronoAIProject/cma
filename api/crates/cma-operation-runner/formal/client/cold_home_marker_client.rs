use cma_operation_runner::fenced_timeout::cold_home_marker_rules::{
    cold_home_marker, ColdHomeMarkerIdentity, ObservedColdHomeMarker,
};
use vstd::prelude::*;

verus! {

fn marker_fixture(
    request_digest: &str, fields: usize, single_send: Option<bool>,
) -> (out: ObservedColdHomeMarker<'_>)
    ensures out.identity.operation@ == "create"@ && out.identity.originating_fence == 17
        && out.identity.allocation@ == "allocation"@ && out.identity.runtime_generation == 3
        && out.identity.request_digest@ == request_digest@ && out.fields == fields && out.single_send == single_send,
{
    ObservedColdHomeMarker {
        identity: ColdHomeMarkerIdentity {
            operation: "create", originating_fence: 17, allocation: "allocation",
            runtime_generation: 3, request_digest,
        },
        fields, single_send,
    }
}

pub fn check_cold_home_marker(digest: &str, foreign_digest: &str) {
    proof {
        reveal_strlit("create");
        reveal_strlit("other-operation");
        reveal_strlit("allocation");
        reveal_strlit("other-allocation");
    }
    let original = marker_fixture(digest, 5, None);
    let expected = &original.identity;
    let legacy = cold_home_marker(expected, &original);
    let single = cold_home_marker(expected, &marker_fixture(digest, 6, Some(true)));
    let false_tag = cold_home_marker(expected, &marker_fixture(digest, 6, Some(false)));
    let extra = cold_home_marker(expected, &marker_fixture(digest, 7, Some(true)));
    let selected = cold_home_marker(expected, &marker_fixture(foreign_digest, 6, Some(true)));
    let operation = cold_home_marker(expected, &ObservedColdHomeMarker {
        identity: ColdHomeMarkerIdentity { operation: "other-operation", ..original.identity },
        fields: 5, single_send: None,
    });
    let fence = cold_home_marker(expected, &ObservedColdHomeMarker {
        identity: ColdHomeMarkerIdentity { originating_fence: 18, ..original.identity },
        fields: 5, single_send: None,
    });
    let allocation = cold_home_marker(expected, &ObservedColdHomeMarker {
        identity: ColdHomeMarkerIdentity { allocation: "other-allocation", ..original.identity },
        fields: 5, single_send: None,
    });
    let generation = cold_home_marker(expected, &ObservedColdHomeMarker {
        identity: ColdHomeMarkerIdentity { runtime_generation: 4, ..original.identity },
        fields: 5, single_send: None,
    });
    assert(legacy is Legacy && single is SingleSend && false_tag is Other && extra is Other && operation is Other && fence is Other && allocation is Other && generation is Other && (selected is SingleSend <==> digest@ == foreign_digest@)); // checks cold_home_marker_result with cold_home_marker_client::check_cold_home_marker in fenced_timeout::cold_home_marker::home_marker_observes_exact_legacy_and_single_send_records
}

}
