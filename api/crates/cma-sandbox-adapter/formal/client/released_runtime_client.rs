use cma_sandbox_adapter::released_runtime::{
    release_uri_admitted, released_image_plan, released_snapshot, same_released_runtime,
    static_release,
};
use cma_sandbox_contract::released_runtime::ReleasedRuntime;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_release_admission(agent: &str, machine: &str, candidate: &str) {
    let output = release_uri_admitted(agent, Some(machine), candidate);
    assert(output == (candidate@ == agent@ || candidate@ == machine@)); // checks release_uri_rule with released_runtime_client::check_release_admission in released_runtime::release_admits_only_either_exact_captured_lane
    let agent_only = release_uri_admitted(agent, None, candidate);
    assert(agent_only == (candidate@ == agent@));
}

pub fn check_static_release(agent: String, machine: Option<String>) {
    let ghost original_agent = agent;
    let ghost original_machine = machine;
    let release = static_release(agent, machine);
    let ghost expected = release.revision == 0 && release.agent == original_agent
        && release.machine == original_machine && release.lane_revisions.is_none();
    assert(expected); // checks static_release_rule with released_runtime_client::check_static_release in released_runtime::release_identity_keeps_both_lane_revisions_and_matches_the_stale_refusal
}

pub fn check_release_identity(left: &ReleasedRuntime, right: &ReleasedRuntime) {
    let result = same_released_runtime(left, right);
    let ghost same = left.revision == right.revision
        && left.agent@ == right.agent@
        && match (&left.machine, &right.machine) {
            (Some(a), Some(b)) => a@ == b@,
            (None, None) => true,
            _ => false,
        }
        && left.lane_revisions == right.lane_revisions;
    assert(result == same); // checks current_release_rule with released_runtime_client::check_release_identity in released_runtime::release_identity_keeps_both_lane_revisions_and_matches_the_stale_refusal
}

pub fn check_image_labels(uri: String, version: &str) {
    let ghost original_uri = uri;
    let keys = ["dev.chrono.cma.runtime-contract", "dev.chrono.cma.runtime-bootstrap", "dev.chrono.cma.home-layout"];
    let plan = released_image_plan(uri, keys, version);
    let ghost exact = plan.uri == original_uri
        && plan.labels[0] == ("dev.chrono.cma.runtime-contract", version)
        && plan.labels[1] == ("dev.chrono.cma.runtime-bootstrap", "1")
        && plan.labels[2] == ("dev.chrono.cma.home-layout", "2");
    assert(exact); // checks released_image_plan_rule with released_runtime_client::check_image_labels in released_runtime::release_image_preserves_the_full_uri_and_all_three_labels
}

pub fn check_snapshot(release: &ReleasedRuntime) {
    let snapshot = released_snapshot(release);
    let ghost exact = snapshot.revision == release.revision
        && snapshot.agent@ == release.agent@
        && match (snapshot.machine, &release.machine) {
            (Some(a), Some(b)) => a@ == b@,
            (None, None) => true,
            _ => false,
        }
        && snapshot.lane_revisions == release.lane_revisions;
    assert(exact); // checks released_snapshot_rule with released_runtime_client::check_snapshot in released_runtime::release_identity_keeps_both_lane_revisions_and_matches_the_stale_refusal
}

}
