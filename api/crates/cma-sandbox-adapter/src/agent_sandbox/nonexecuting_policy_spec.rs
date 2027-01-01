verus! {

pub open spec fn nonexecuting_contains_observation_rule(
    observations: Seq<bool>, expected: bool, result: bool,
) -> bool {
    result <==> exists |index: int| 0 <= index < observations.len()
        && (#[trigger] observations[index]) == expected
}

pub open spec fn nonexecuting_identifier_allowed_rule(bytes: usize, control: bool, result: bool) -> bool {
    result == (1 <= bytes <= 512 && !control)
}

pub open spec fn nonexecuting_inspectable_phase_rule(deleting: bool, phase: Option<&str>, result: bool) -> bool {
    result == (!deleting && match phase { Some(value) => value@ == "Running"@ || value@ == "Failed"@, None => false })
}

pub open spec fn nonexecuting_inspection_mode_rule(mode: Option<&str>, result: bool) -> bool {
    result == (match mode { Some(value) => value@ != "Suspended"@, None => true })
}

pub open spec fn nonexecuting_single_runtime_rule(count: usize, first: Option<&str>, result: bool) -> bool {
    result == (count == 1 && match first { Some(value) => value@ == "runtime"@, None => false })
}

pub open spec fn nonexecuting_observed_image_matches_rule(image: Option<&str>, expected: &str, result: bool) -> bool {
    result == (match image { Some(value) => value@ == expected@, None => false })
}

pub open spec fn nonexecuting_home_mount_matches_rule(name: &str, pvc: Option<(&str, Option<bool>)>, storage: &str, result: bool) -> bool {
    result == (name@ == "home"@ && match pvc { Some((claim, read_only)) => claim@ == storage@ && read_only != Some(true), None => false })
}

pub open spec fn nonexecuting_stopped_container_allowed_rule(ready: bool, started: Option<bool>, restart: i32, result: bool) -> bool {
    result == (!ready && started != Some(true) && restart >= 0)
}

pub open spec fn nonexecuting_stopped_exit_source_rule(running: bool, waiting: Option<Option<&str>>, current: bool, restart: i32, result: ExitSource) -> bool {
    result == (if running { ExitSource::None } else { match (waiting, current) { (None, true) => ExitSource::Current, (Some(Some(reason)), false) if reason@ == "CrashLoopBackOff"@ && restart > 0 => ExitSource::Previous, _ => ExitSource::None } })
}

pub open spec fn nonexecuting_stopped_exit_allowed_rule(reason: Option<&str>, code: i32, signal: Option<i32>, started: bool, finished: bool, reversed: bool, result: bool) -> bool {
    result == ((match reason { Some(value) => value@ == "Error"@, None => false }) && code > 0 && (signal == None || signal == Some(0)) && started && finished && !reversed)
}

pub open spec fn nonexecuting_reported_container_matches_rule(observed: Option<&str>, expected: &str, result: bool) -> bool {
    result == (match observed { Some(value) => value@ == expected@, None => true })
}

pub open spec fn nonexecuting_ephemeral_status_allowed_rule(duplicate: bool, ready: bool, started: Option<bool>, restart: i32, previous: bool, result: bool) -> bool {
    result == (!duplicate && !ready && started != Some(true) && restart == 0 && !previous)
}

pub open spec fn nonexecuting_ephemeral_exit_allowed_rule(running: bool, waiting: bool, started: bool, finished: bool, ordered: bool, result: bool) -> bool {
    result == (!running && !waiting && started && finished && ordered)
}

pub open spec fn nonexecuting_same_optional_identifier_rule(observed: Option<&str>, recorded: Option<&str>, result: bool) -> bool {
    result == (match (observed, recorded) { (Some(observed), Some(recorded)) => observed@ == recorded@, (None, None) => true, _ => false })
}

pub open spec fn nonexecuting_completed_init_allowed_rule(running: bool, waiting: bool, exit: Option<(i32, bool)>, result: bool) -> bool {
    result == (!running && !waiting && exit == Some((0, true)))
}

pub open spec fn nonexecuting_proof_version_rule(has_idle: bool, result: u32) -> bool {
    result == (if has_idle { 2u32 } else { 1u32 })
}

pub open spec fn nonexecuting_proof_length_allowed_rule(bytes: usize, result: bool) -> bool {
    result == (bytes <= 4096)
}

pub open spec fn nonexecuting_valid_sandbox_generation_rule(generation: i64, result: bool) -> bool {
    result == (generation > 0)
}

pub open spec fn nonexecuting_idle_reread_matches_rule(pod_equal: bool, fresh_version: Option<&str>, original_version: Option<&str>, result: bool) -> bool {
    result == (pod_equal && match (fresh_version, original_version) {
        (Some(fresh), Some(original)) => fresh@ == original@,
        (None, None) => true,
        _ => false,
    })
}

pub open spec fn nonexecuting_suspension_evidence_matches_rule(equality: Option<bool>, result: bool) -> bool {
    result == (equality == Some(true))
}

pub open spec fn nonexecuting_prior_exit_available_rule(running: bool, waiting: bool, terminated: bool, result: bool) -> bool {
    result == (!running && !waiting && terminated)
}

pub open spec fn nonexecuting_timestamps_ordered_rule(start: Option<i128>, finish: Option<i128>, result: bool) -> bool {
    result == (match (start, finish) {
        (Some(start), Some(finish)) => start <= finish,
        _ => false,
    })
}

pub open spec fn nonexecuting_same_roster_length_rule(actual: usize, expected: usize, result: bool) -> bool {
    result == (actual == expected)
}

pub open spec fn nonexecuting_unique_status_at(names: Seq<&str>, name: &str, index: int) -> bool {
    0 <= index < names.len() && names[index]@ == name@
        && (forall |other: int| 0 <= other < names.len() && (#[trigger] names[other])@ == name@ ==> other == index)
}

pub open spec fn nonexecuting_unique_status_index_rule(
    names: Seq<&str>, name: &str, require_nonempty: bool, result: Option<usize>,
) -> bool {
    let admits_name = !require_nonempty || name@.len() > 0;
    match result {
        Some(index) => admits_name && nonexecuting_unique_status_at(names, name, index as int),
        None => !admits_name || (forall |index: int| 0 <= index < names.len() ==>
            !#[trigger] nonexecuting_unique_status_at(names, name, index)),
    }
}

pub open spec fn nonexecuting_same_text_sequence_rule(actual: Seq<String>, expected: Seq<String>, result: bool) -> bool {
    result == (actual.len() == expected.len()
        && (forall |i: int| 0 <= i < actual.len() ==> (#[trigger] actual[i])@ == (#[trigger] expected[i])@))
}

pub open spec fn nonexecuting_same_container_fields_rule(
    actual: ContainerFields, expected: ContainerFields, env_equal: bool, env_from_equal: bool, result: bool,
) -> bool {
    result == (actual.name@ == expected.name@
        && nonexecuting_same_optional_identifier_rule(actual.image, expected.image, true)
        && nonexecuting_same_text_sequence_rule(actual.command@, expected.command@, true)
        && nonexecuting_same_text_sequence_rule(actual.args@, expected.args@, true)
        && env_equal && env_from_equal)
}

pub open spec fn nonexecuting_same_mount_fields_rule(actual: MountFields, expected: MountFields, result: bool) -> bool {
    result == (actual.name@ == expected.name@ && actual.path@ == expected.path@
        && actual.read_only == expected.read_only && actual.sub_path@ == expected.sub_path@
        && actual.sub_path_expr@ == expected.sub_path_expr@
        && nonexecuting_same_optional_identifier_rule(actual.propagation, expected.propagation, true)
        && nonexecuting_same_optional_identifier_rule(actual.recursive_read_only, expected.recursive_read_only, true))
}

}
