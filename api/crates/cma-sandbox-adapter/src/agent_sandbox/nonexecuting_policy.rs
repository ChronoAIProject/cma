//! Qualification rules for the original stopped and idle Runtime evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("nonexecuting_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_contains_observation_rule(observations@, expected, result)))]
pub fn contains_observation(observations: &[bool], expected: bool) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observations.len(),
            forall |previous: int| 0 <= previous < index ==>
                (#[trigger] observations@[previous]) != expected,
        decreases observations.len() - index,
    ))]
    while index < observations.len() {
        if observations[index] == expected {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitSource {
    Current,
    Previous,
    None,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_identifier_allowed_rule(bytes, control, result)))]
pub fn identifier_allowed(bytes: usize, control: bool) -> bool {
    bytes > 0 && bytes <= 512 && !control
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_inspectable_phase_rule(deleting, phase, result)))]
pub fn inspectable_phase(deleting: bool, phase: Option<&str>) -> bool {
    !deleting && matches!(phase, Some(phase) if phase == "Running" || phase == "Failed")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_inspection_mode_rule(mode, result)))]
pub fn inspection_mode(mode: Option<&str>) -> bool {
    !matches!(mode, Some(mode) if mode == "Suspended")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_single_runtime_rule(count, first, result)))]
pub fn single_runtime(count: usize, first: Option<&str>) -> bool {
    count == 1 && matches!(first, Some(name) if name == "runtime")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_observed_image_matches_rule(image, expected, result)))]
pub fn observed_image_matches(image: Option<&str>, expected: &str) -> bool {
    matches!(image, Some(value) if value == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_home_mount_matches_rule(name, pvc, storage, result)))]
pub fn home_mount_matches(name: &str, pvc: Option<(&str, Option<bool>)>, storage: &str) -> bool {
    name == "home"
        && matches!(pvc, Some((claim, read_only)) if claim == storage && !matches!(read_only, Some(true)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_stopped_container_allowed_rule(ready, started, restart, result)))]
pub fn stopped_container_allowed(ready: bool, started: Option<bool>, restart: i32) -> bool {
    !ready && !matches!(started, Some(true)) && restart >= 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_stopped_exit_source_rule(running, waiting, current, restart, result)))]
pub fn stopped_exit_source(
    running: bool,
    waiting: Option<Option<&str>>,
    current: bool,
    restart: i32,
) -> ExitSource {
    if running {
        ExitSource::None
    } else {
        match (waiting, current) {
            (None, true) => ExitSource::Current,
            (Some(Some(reason)), false) if reason == "CrashLoopBackOff" && restart > 0 => {
                ExitSource::Previous
            }
            _ => ExitSource::None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_stopped_exit_allowed_rule(reason, code, signal, started, finished, reversed, result)))]
pub fn stopped_exit_allowed(
    reason: Option<&str>,
    code: i32,
    signal: Option<i32>,
    started: bool,
    finished: bool,
    reversed: bool,
) -> bool {
    matches!(reason, Some(value) if value == "Error")
        && code > 0
        && matches!(signal, None | Some(0))
        && started
        && finished
        && !reversed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_reported_container_matches_rule(observed, expected, result)))]
pub fn reported_container_matches(observed: Option<&str>, expected: &str) -> bool {
    match observed {
        Some(value) => value == expected,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_ephemeral_status_allowed_rule(duplicate, ready, started, restart, previous, result)))]
pub fn ephemeral_status_allowed(
    duplicate: bool,
    ready: bool,
    started: Option<bool>,
    restart: i32,
    previous: bool,
) -> bool {
    !duplicate && !ready && !matches!(started, Some(true)) && restart == 0 && !previous
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_ephemeral_exit_allowed_rule(running, waiting, started, finished, ordered, result)))]
pub fn ephemeral_exit_allowed(
    running: bool,
    waiting: bool,
    started: bool,
    finished: bool,
    ordered: bool,
) -> bool {
    !running && !waiting && started && finished && ordered
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_same_optional_identifier_rule(observed, recorded, result)))]
pub fn same_optional_identifier(observed: Option<&str>, recorded: Option<&str>) -> bool {
    match (observed, recorded) {
        (Some(observed), Some(recorded)) => observed == recorded,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_completed_init_allowed_rule(running, waiting, exit, result)))]
pub fn completed_init_allowed(running: bool, waiting: bool, exit: Option<(i32, bool)>) -> bool {
    !running && !waiting && matches!(exit, Some((0, true)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_proof_version_rule(has_idle, result)))]
pub fn proof_version(has_idle: bool) -> u32 {
    if has_idle {
        2
    } else {
        1
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_proof_length_allowed_rule(bytes, result)))]
pub fn proof_length_allowed(bytes: usize) -> bool {
    bytes <= 4096
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_valid_sandbox_generation_rule(generation, result)))]
pub fn valid_sandbox_generation(generation: i64) -> bool {
    generation > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_idle_reread_matches_rule(pod_equal, fresh_version, original_version, result)))]
pub fn idle_reread_matches(
    pod_equal: bool,
    fresh_version: Option<&str>,
    original_version: Option<&str>,
) -> bool {
    pod_equal && same_optional_identifier(fresh_version, original_version)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_suspension_evidence_matches_rule(equality, result)))]
pub fn suspension_evidence_matches(equality: Option<bool>) -> bool {
    equality == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_prior_exit_available_rule(running, waiting, terminated, result)))]
pub fn prior_exit_available(running: bool, waiting: bool, terminated: bool) -> bool {
    !running && !waiting && terminated
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_timestamps_ordered_rule(start, finish, result)))]
pub fn timestamps_ordered(start: Option<i128>, finish: Option<i128>) -> bool {
    matches!((start, finish), (Some(start), Some(finish)) if start <= finish)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_same_roster_length_rule(actual, expected, result)))]
pub fn same_roster_length(actual: usize, expected: usize) -> bool {
    actual == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_unique_status_index_rule(names@, name, require_nonempty, result)))]
pub fn unique_status_index(names: &[&str], name: &str, require_nonempty: bool) -> Option<usize> {
    if require_nonempty && name.is_empty() {
        return None;
    }
    let mut found: Option<usize> = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= names.len(),
            !require_nonempty || name@.len() > 0,
            found is Some ==> (found->0 < index && (names@[found->0 as int])@ == name@),
            forall |i: int| 0 <= i < index && (#[trigger] names@[i])@ == name@ ==>
                found == Some(i as usize),
        decreases names.len() - index,
    ))]
    for index in 0..names.len() {
        if names[index] == name {
            if let Some(_previous) = found {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert((names@[_previous as int])@ == name@);
                    assert((names@[index as int])@ == name@);
                    assert forall |candidate: int| 0 <= candidate < names@.len()
                        implies !#[trigger] nonexecuting_unique_status_at(names@, name, candidate) by {
                        if nonexecuting_unique_status_at(names@, name, candidate) {
                            let other = if candidate == _previous { index as int } else { _previous as int };
                            assert((names@[other])@ != name@);
                            assert((names@[other])@ == name@);
                        }
                    }
                }
                return None;
            }
            found = Some(index);
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        match found {
            Some(index) => {
                assert(nonexecuting_unique_status_at(names@, name, index as int));
            },
            None => {
                assert forall |index: int| 0 <= index < names@.len()
                    implies !#[trigger] nonexecuting_unique_status_at(names@, name, index) by {
                    if nonexecuting_unique_status_at(names@, name, index) {
                        assert((names@[index])@ == name@);
                        assert(found == Some(index as usize));
                    }
                }
            },
        }
    }
    found
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ContainerFields<'a> {
    pub name: &'a str,
    pub image: Option<&'a str>,
    pub command: &'a [String],
    pub args: &'a [String],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_same_text_sequence_rule(actual@, expected@, result)))]
pub fn same_text_sequence(actual: &[String], expected: &[String]) -> bool {
    if actual.len() != expected.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            actual.len() == expected.len(), index <= actual.len(),
            forall |i: int| 0 <= i < index ==>
                (#[trigger] actual@[i])@ == (#[trigger] expected@[i])@,
        decreases actual.len() - index,
    ))]
    for index in 0..actual.len() {
        if actual[index].as_str() != expected[index].as_str() {
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_same_container_fields_rule(actual, expected, env_equal, env_from_equal, result)))]
pub fn same_container_fields(
    actual: ContainerFields<'_>,
    expected: ContainerFields<'_>,
    env_equal: bool,
    env_from_equal: bool,
) -> bool {
    actual.name == expected.name
        && same_optional_identifier(actual.image, expected.image)
        && same_text_sequence(actual.command, expected.command)
        && same_text_sequence(actual.args, expected.args)
        && env_equal
        && env_from_equal
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MountFields<'a> {
    pub name: &'a str,
    pub path: &'a str,
    pub read_only: bool,
    pub sub_path: &'a str,
    pub sub_path_expr: &'a str,
    pub propagation: Option<&'a str>,
    pub recursive_read_only: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonexecuting_same_mount_fields_rule(actual, expected, result)))]
pub fn same_mount_fields(actual: MountFields<'_>, expected: MountFields<'_>) -> bool {
    actual.name == expected.name
        && actual.path == expected.path
        && actual.read_only == expected.read_only
        && actual.sub_path == expected.sub_path
        && actual.sub_path_expr == expected.sub_path_expr
        && same_optional_identifier(actual.propagation, expected.propagation)
        && same_optional_identifier(actual.recursive_read_only, expected.recursive_read_only)
}
