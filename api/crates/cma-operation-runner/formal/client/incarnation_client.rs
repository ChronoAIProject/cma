use cma_operation_runner::agent_ownership::incarnation::{
    container_at, first_mount_marker, first_mount_window, incarnation_claim_allowed,
    incarnation_prefix, mount_columns, mount_window, pod_mount_evidence, pod_mount_result,
    prior_incarnation_matches, safe_incarnation, safe_incarnation_result, safe_token, saw_volume, select_pod_mount,
    token_byte, IncarnationIdentity, MountObservation, PodMountEvidence,
};

verus! {

pub fn check_incarnation_token_byte() {
    let accepted = token_byte(b'_');
    assert(accepted); // checks token_byte_result with check_incarnation_token_byte in incarnation::incarnation_tokens_require_the_complete_ascii_shape
    let refused = token_byte(b'/');
    assert(!refused);
}

pub fn check_incarnation_token() {
    use vstd::string::StringSliceAdditionalSpecFns;
    proof {
        reveal_strlit("");
        reveal_strlit("p");
        vstd::string::is_ascii_spec_bytes("p");
        assert("p".spec_bytes() =~= seq![b'p']);
    }
    let absent = safe_token("");
    assert(!absent); // checks safe_token_result with check_incarnation_token in incarnation::incarnation_tokens_require_the_complete_ascii_shape
    let accepted = safe_token("p");
    assert(accepted);
}

pub fn check_incarnation_components() {
    let incomplete = safe_incarnation(b"a/");
    assert(!incomplete); // checks safe_incarnation_result with check_incarnation_components in incarnation::incarnation_tokens_require_the_complete_ascii_shape
    let complete: &[u8] = &[b'a', b'/', b'1'];
    proof {
        assert(complete@ =~= seq![b'a', b'/', b'1']);
        prove_a1_shape(complete@);
    }
    let accepted = safe_incarnation(complete);
    assert(accepted);
}

proof fn prove_a1_shape(bytes: Seq<u8>)
    requires bytes == seq![b'a', b'/', b'1'],
    ensures incarnation_prefix(bytes, 3, Some(1usize)),
{
    assert forall|i: int| 0 <= i < 3 && i != 1 implies #[trigger] bytes[i] == b'a' || bytes[i] == b'1' by {};
}

pub fn check_incarnation_claim_pid() {
    use vstd::string::StringSliceAdditionalSpecFns;
    proof {
        reveal_strlit("p");
        reveal_strlit("i");
        vstd::string::is_ascii_spec_bytes("p");
        vstd::string::is_ascii_spec_bytes("i");
        assert("p".spec_bytes() =~= seq![b'p']);
        assert("i".spec_bytes() =~= seq![b'i']);
    }
    let refused = incarnation_claim_allowed(0, "p", "i");
    assert(!refused); // checks incarnation_claim_result with check_incarnation_claim_pid in incarnation::process_incarnation_requires_exact_pid_and_byte_bounds
    let accepted = incarnation_claim_allowed(1, "p", "i");
    assert(accepted);
}

pub fn check_prior_incarnation_identity() {
    use vstd::string::StringSliceAdditionalSpecFns;
    proof {
        reveal_strlit("p");
        reveal_strlit("a/2");
        reveal_strlit("a/1");
        reveal_strlit("n");
        reveal_strlit("o");
        vstd::string::is_ascii_spec_bytes("a/1");
        vstd::string::is_ascii_spec_bytes("o");
        assert("a/1".spec_bytes() =~= seq![b'a', b'/', b'1']);
        assert("o".spec_bytes() =~= seq![b'o']);
        prove_a1_shape("a/1".spec_bytes());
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
    let root: &[u8] = &[b'x', b'/', b'o', b'/', b'z', b'/', b'o', b'/'];
    let marker: &[u8] = &[b'/', b'o', b'/'];
    proof {
        assert(root@ =~= seq![b'x', b'/', b'o', b'/', b'z', b'/', b'o', b'/']);
        assert(marker@ =~= seq![b'/', b'o', b'/']);
        assert(mount_window(root@, marker@, 1));
        assert(!mount_window(root@, marker@, 0));
    }
    let earliest = first_mount_marker(root, marker);
    assert(earliest == Some(1usize)); // checks mount_marker_result with check_first_mount_marker in incarnation::pod_mount_uses_the_first_marker_and_exact_mount_point
    let absent = first_mount_marker(b"/o", b"/o/");
    assert(absent is None);
}

pub fn check_pod_mount_evidence() {
    use vstd::string::StringSliceAdditionalSpecFns;
    proof {
        reveal_strlit("/tmp");
        reveal_strlit("/tmp/other");
        reveal_strlit("/dev/termination-log");
        reveal_strlit("/v/");
        vstd::string::is_ascii_spec_bytes("/v/");
        assert("/v/".spec_bytes() =~= seq![b'/', b'v', b'/']);
        assert(mount_window("/v/".spec_bytes(), "/v/".spec_bytes(), 0));
    }
    let volume = pod_mount_evidence("/v/", "/tmp", "/v/", "/c/");
    assert(volume is Volume); // checks pod_mount_result with check_pod_mount_evidence in incarnation::pod_mount_uses_the_first_marker_and_exact_mount_point
    let other = pod_mount_evidence("/v/", "/tmp/other", "/v/", "/c/");
    assert(other is Other);
}

pub fn check_pod_mount_selection() {
    let absent = select_pod_mount(&[], "v", "c");
    assert(absent is None); // checks select_pod_mount_result with check_pod_mount_selection in incarnation::pod_mount_requires_a_volume_and_keeps_the_last_valid_log
}

proof fn volume_mount_example()
    ensures pod_mount_result("v", "/tmp", "v", "c", PodMountEvidence::Volume),
{
    use vstd::string::StringSliceAdditionalSpecFns;
    reveal_strlit("v");
    reveal_strlit("/tmp");
    reveal_strlit("/dev/termination-log");
    vstd::string::is_ascii_spec_bytes("v");
    assert("v".spec_bytes() =~= seq![b'v']);
    assert(mount_window("v".spec_bytes(), "v".spec_bytes(), 0));
}

proof fn termination_mount_example()
    ensures pod_mount_result("ca/1", "/dev/termination-log", "v", "c", PodMountEvidence::Container(1)),
{
    use vstd::string::StringSliceAdditionalSpecFns;
    reveal_strlit("c");
    reveal_strlit("ca/1");
    reveal_strlit("/tmp");
    reveal_strlit("/dev/termination-log");
    vstd::string::is_ascii_spec_bytes("c");
    vstd::string::is_ascii_spec_bytes("ca/1");
    assert("c".spec_bytes() =~= seq![b'c']);
    assert("ca/1".spec_bytes() =~= seq![b'c', b'a', b'/', b'1']);
    assert(first_mount_window("ca/1".spec_bytes(), "c".spec_bytes(), 0));
    let suffix = "ca/1".spec_bytes().subrange(1, 4);
    assert(suffix =~= seq![b'a', b'/', b'1']);
    prove_a1_shape(suffix);
    assert(safe_incarnation_result(suffix, true));
}

pub fn check_pod_mount_selects_the_proved_log() {
    let mounts: &[MountObservation<'_>] = &[
        MountObservation { root: "v", mount_point: "/tmp" },
        MountObservation { root: "ca/1", mount_point: "/dev/termination-log" },
    ];
    proof {
        volume_mount_example();
        termination_mount_example();
        assert(mounts@.len() == 2);
        assert(pod_mount_result(mounts@[0].root, mounts@[0].mount_point, "v", "c", PodMountEvidence::Volume));
        assert(saw_volume(mounts@, "v", "c", 2));
        assert(container_at(mounts@, 1, "v", "c", 1));
    }
    let selected = select_pod_mount(mounts, "v", "c");
    assert(selected == Some((1usize, 1usize)));
}

pub fn check_mount_columns() {
    let short = mount_columns(&["1", "0", "8:1", "/volume"]);
    assert(short is None); // checks mount_columns_result with check_mount_columns in incarnation::mount_columns_require_root_and_mount_point_in_order
    let row = mount_columns(&["1", "0", "8:1", "/volume", "/tmp"]);
    assert(row matches Some(observed) && observed.root@ == "/volume"@ && observed.mount_point@ == "/tmp"@);
}

}
