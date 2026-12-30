use cma_operation_runner::agent_ownership::incarnation::{
    first_mount_marker, incarnation_claim_allowed, mount_columns, pod_mount_evidence, prior_incarnation_matches,
    safe_incarnation, safe_token, select_pod_mount, token_byte, IncarnationIdentity, PodMountEvidence,
};

verus! {

pub fn check_incarnation_token_byte() {
    let accepted = token_byte(b'_');
    assert(accepted); // checks token_byte_result with check_incarnation_token_byte in incarnation::incarnation_tokens_require_the_complete_ascii_shape
    let refused = token_byte(b'/');
    assert(!refused);
}

pub fn check_incarnation_token() {
    proof { reveal_strlit(""); reveal_strlit("p"); }
    let absent = safe_token("");
    assert(!absent); // checks safe_token_result with check_incarnation_token in incarnation::incarnation_tokens_require_the_complete_ascii_shape
    let accepted = safe_token("p");
    assert(accepted);
}

pub fn check_incarnation_components() {
    let incomplete = safe_incarnation(b"a/");
    assert(!incomplete); // checks safe_incarnation_result with check_incarnation_components in incarnation::incarnation_tokens_require_the_complete_ascii_shape
    let accepted = safe_incarnation(b"a/1");
    assert(accepted);
}

pub fn check_incarnation_claim_pid() {
    proof { reveal_strlit("p"); reveal_strlit("i"); }
    let refused = incarnation_claim_allowed(0, "p", "i");
    assert(!refused); // checks incarnation_claim_result with check_incarnation_claim_pid in incarnation::process_incarnation_requires_exact_pid_and_byte_bounds
    let accepted = incarnation_claim_allowed(1, "p", "i");
    assert(accepted);
}

pub fn check_prior_incarnation_identity() {
    proof {
        reveal_strlit("p");
        reveal_strlit("a/2");
        reveal_strlit("a/1");
        reveal_strlit("n");
        reveal_strlit("o");
    }
    let current = IncarnationIdentity { pod_uid: "p", container_incarnation: "a/2", instance_id: "n" };
    let other = IncarnationIdentity { pod_uid: "p", container_incarnation: "a/1", instance_id: "n" };
    let refused = prior_incarnation_matches(current, other);
    assert(!refused); // checks prior_incarnation_result with check_prior_incarnation_identity in incarnation::terminal_incarnation_requires_an_exact_distinct_prior_record
    let distinct = IncarnationIdentity { instance_id: "o", ..other };
    let accepted = prior_incarnation_matches(current, distinct);
    assert(accepted);
}

pub fn check_first_mount_marker() {
    let earliest = first_mount_marker(b"x/o/z/o/", b"/o/");
    assert(earliest == Some(1usize)); // checks mount_marker_result with check_first_mount_marker in incarnation::pod_mount_uses_the_first_marker_and_exact_mount_point
    let absent = first_mount_marker(b"/o", b"/o/");
    assert(absent is None);
}

pub fn check_pod_mount_evidence() {
    proof {
        reveal_strlit("r/v/empty-dir");
        reveal_strlit("/tmp");
        reveal_strlit("/tmp/other");
        reveal_strlit("/dev/termination-log");
        reveal_strlit("/v/");
        reveal_strlit("/c/");
    }
    let volume = pod_mount_evidence("r/v/empty-dir", "/tmp", "/v/", "/c/");
    assert(volume is Volume); // checks pod_mount_result with check_pod_mount_evidence in incarnation::pod_mount_uses_the_first_marker_and_exact_mount_point
    let other = pod_mount_evidence("r/v/empty-dir", "/tmp/other", "/v/", "/c/");
    assert(other is Other);
}

pub fn check_pod_mount_selection() {
    let absent = select_pod_mount(&[], "/v/", "/c/");
    assert(absent is None); // checks select_pod_mount_result with check_pod_mount_selection in incarnation::pod_mount_requires_a_volume_and_keeps_the_last_valid_log
}

pub fn check_mount_columns() {
    let short = mount_columns(&["1", "0", "8:1", "/volume"]);
    assert(short is None); // checks mount_columns_result with check_mount_columns in incarnation::mount_columns_require_root_and_mount_point_in_order
    let row = mount_columns(&["1", "0", "8:1", "/volume", "/tmp"]);
    assert(row matches Some(observed) && observed.root@ == "/volume"@ && observed.mount_point@ == "/tmp"@);
}

}
