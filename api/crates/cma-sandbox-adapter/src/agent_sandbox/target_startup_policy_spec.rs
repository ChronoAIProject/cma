verus! {

pub open spec fn startup_expectation_rule(uid: &str, generation: u64, accepted: bool) -> bool {
    accepted == (0 < uid@.len() && generation > 0)
}

pub open spec fn startup_subject_rule(
    deleting: bool, uid: Option<&str>, mode: Option<&str>, expected: &str, accepted: bool,
) -> bool {
    accepted == (!deleting && uid is Some && uid->Some_0@ == expected@
        && mode is Some && mode->Some_0@ == "Running"@)
}

pub open spec fn startup_revision_rule(
    observed: u64, target: u64, image: Option<&str>, expected: &str, accepted: bool,
) -> bool {
    accepted == (observed == target && image is Some && image->Some_0@ == expected@)
}

pub open spec fn startup_live_pod_uid_rule(
    deleting: bool, observed: Option<&str>, result: Option<&str>,
) -> bool {
    if deleting || observed is None || observed->Some_0@.len() == 0 {
        result is None
    } else {
        result is Some && result->Some_0@ == observed->Some_0@
    }
}

pub open spec fn startup_template_entry(entry: StartupTemplateContainer<'_>, target: &str) -> bool {
    entry.0 is Some && entry.0->Some_0@ == "runtime"@
        && entry.1 is Some && entry.1->Some_0@ == target@
}

pub open spec fn startup_template_image_rule(
    containers: Seq<StartupTemplateContainer<'_>>, target: &str, accepted: bool,
) -> bool {
    accepted == (exists |i: int| 0 <= i < containers.len()
        && startup_template_entry(#[trigger] containers[i], target))
}

pub open spec fn startup_exit_container_rule(
    observed: Option<&str>, code: i32, finished: bool, result: Option<&str>,
) -> bool {
    result == if code != 0 && finished {
        match observed {
            Some(id) if 0 < id@.len() => Some(id),
            _ => None,
        }
    } else {
        None
    }
}

pub open spec fn startup_termination_source_rule(
    active_id: Option<&str>, current_id: Option<Option<&str>>, source: TerminationSource,
) -> bool {
    let conflicts = match (active_id, current_id) {
        (Some(active), Some(Some(current))) => active@.len() > 0 && active@ != current@,
        (Some(active), Some(None)) => active@.len() > 0,
        _ => false,
    };
    match source {
        TerminationSource::Prior => current_id is None,
        TerminationSource::Current => current_id is Some && !conflicts,
        TerminationSource::Refuse => conflicts,
    }
}

pub open spec fn startup_runtime_index_rule(names: Seq<&str>, result: Option<usize>) -> bool {
    match result {
        Some(i) => i < names.len() && names[i as int]@ == "runtime"@
            && (forall |j: int| 0 <= j < i ==> #[trigger] names[j]@ != "runtime"@),
        None => forall |j: int| 0 <= j < names.len() ==> #[trigger] names[j]@ != "runtime"@,
    }
}

pub open spec fn startup_spec_image_rule(observed: &str, target: &str, accepted: bool) -> bool {
    accepted == (observed@ == target@)
}

pub open spec fn startup_unready_rule(ready: bool, accepted: bool) -> bool {
    accepted != ready
}

pub open spec fn startup_bytes_at(input: Seq<u8>, offset: int, expected: Seq<u8>) -> bool {
    &&& 0 <= offset <= input.len()
    &&& expected.len() <= input.len() - offset
    &&& forall |i: int| 0 <= i < expected.len() ==> input[offset + i] == #[trigger] expected[i]
}

pub open spec fn startup_match_at_rule(
    input: Seq<u8>, offset: int, expected: Seq<u8>, accepted: bool,
) -> bool {
    accepted == startup_bytes_at(input, offset, expected)
}

pub open spec fn startup_digest_suffix_rule(input: Seq<u8>, offset: int) -> bool {
    &&& 0 <= offset <= input.len()
    &&& offset == 0 || input[offset - 1] == b'@'
    &&& forall |i: int| offset <= i < input.len() ==> #[trigger] input[i] != b'@'
}

pub open spec fn startup_digest_hex(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
}

pub open spec fn startup_digest_marker() -> Seq<u8> {
    seq![b'@', b's', b'h', b'a', b'2', b'5', b'6', b':']
}

pub open spec fn startup_target_qualified(target: Seq<u8>) -> bool {
    &&& target.len() >= 72
    &&& startup_bytes_at(target, target.len() - 72, startup_digest_marker())
    &&& forall |i: int| target.len() - 64 <= i < target.len() ==> startup_digest_hex(#[trigger] target[i])
}

pub open spec fn startup_target_digest_rule(target: Seq<u8>, result: Option<usize>) -> bool {
    match result {
        Some(i) => startup_target_qualified(target) && i as int == target.len() - 71,
        None => !startup_target_qualified(target),
    }
}

pub open spec fn startup_pullable_prefix() -> Seq<u8> {
    seq![b'd', b'o', b'c', b'k', b'e', b'r', b'-', b'p', b'u', b'l', b'l', b'a', b'b', b'l', b'e', b':', b'/', b'/']
}

pub open spec fn startup_containerd_prefix() -> Seq<u8> {
    seq![b'c', b'o', b'n', b't', b'a', b'i', b'n', b'e', b'r', b'd', b':', b'/', b'/']
}

pub open spec fn startup_docker_prefix() -> Seq<u8> {
    seq![b'd', b'o', b'c', b'k', b'e', b'r', b':', b'/', b'/']
}

pub open spec fn startup_prefix_offset(observed: Seq<u8>) -> int {
    if startup_bytes_at(observed, 0, startup_pullable_prefix()) {
        18
    } else if startup_bytes_at(observed, 0, startup_containerd_prefix()) {
        13
    } else if startup_bytes_at(observed, 0, startup_docker_prefix()) {
        9
    } else {
        0
    }
}

pub open spec fn startup_image_offset_rule(observed: Seq<u8>, offset: int) -> bool {
    0 <= offset <= observed.len() && offset == startup_prefix_offset(observed)
}

pub open spec fn startup_exact_suffix(input: Seq<u8>, start: int, expected: Seq<u8>) -> bool {
    input.len() - start == expected.len() && startup_bytes_at(input, start, expected)
}

pub open spec fn startup_image_id_rule(observed: Seq<u8>, target: Seq<u8>, accepted: bool) -> bool {
    let start = startup_prefix_offset(observed);
    let image = observed.subrange(start, observed.len() as int);
    let digest = target.subrange(target.len() - 71, target.len() as int);
    accepted == (observed.len() > 0 && startup_target_qualified(target)
        && (startup_exact_suffix(observed, start, target)
            || (exists |offset: int| #[trigger] startup_digest_suffix_rule(image, offset)
                && startup_exact_suffix(image, offset, digest))))
}

}
