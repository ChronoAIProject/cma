use cma_sandbox_domain::retained_launch_protocol::{
    launch_protocol_binds, same_launch_input_protocol, LaunchInputProtocolView,
};
use vstd::prelude::*;

verus! {

pub fn check_retained_launch_protocol(
    left: &LaunchInputProtocolView<'_>,
    right: &LaunchInputProtocolView<'_>,
) {
    let equal = same_launch_input_protocol(left, right);
    assert(equal ==> left.initiation_sha256@ == right.initiation_sha256@); // checks retained_launch_protocol_rule with retained_launch_protocol_client::check_retained_launch_protocol in retained_launch_protocol::protocol_equality_and_binding_keep_distinct_evidence
    assert(equal == (left.schema_version == right.schema_version
        && left.launch_id@ == right.launch_id@ && left.command_fingerprint@ == right.command_fingerprint@
        && left.created_at@ == right.created_at@ && left.initiation_sha256@ == right.initiation_sha256@));
    proof { reveal_strlit("before"); reveal_strlit("after"); }
    let first = LaunchInputProtocolView {
        schema_version: 1, launch_id: "lch_a", command_fingerprint: "f",
        created_at: "t", initiation_sha256: "before",
    };
    let changed = LaunchInputProtocolView {
        schema_version: 1, launch_id: "lch_a", command_fingerprint: "f",
        created_at: "t", initiation_sha256: "after",
    };
    let replay = same_launch_input_protocol(&first, &first);
    let refused = same_launch_input_protocol(&first, &changed);
    assert(replay && !refused);
}

pub fn check_retained_launch_binding(
    stored: &LaunchInputProtocolView<'_>, launch_id: &str, fingerprint: &str, created_at: &str,
) {
    let binds = launch_protocol_binds(stored, launch_id, fingerprint, created_at);
    assert(binds ==> stored.schema_version == 1); // checks retained_launch_binding_rule with retained_launch_protocol_client::check_retained_launch_binding in retained_launch_protocol::protocol_equality_and_binding_keep_distinct_evidence
    assert(binds == (stored.schema_version == 1 && stored.launch_id@ == launch_id@
        && stored.command_fingerprint@ == fingerprint@ && stored.created_at@ == created_at@));
    let accepted = LaunchInputProtocolView {
        schema_version: 1, launch_id: "lch_a", command_fingerprint: "f",
        created_at: "t", initiation_sha256: "before",
    };
    let other_schema = LaunchInputProtocolView {
        schema_version: 2, launch_id: "lch_a", command_fingerprint: "f",
        created_at: "t", initiation_sha256: "before",
    };
    let exact = launch_protocol_binds(&accepted, "lch_a", "f", "t");
    let refused = launch_protocol_binds(&other_schema, "lch_a", "f", "t");
    assert(exact && !refused);
}

}
