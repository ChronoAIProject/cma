use cma_sandbox_ops::lifecycle_admission_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_task_experience_granted_rule(task: bool, desktop: bool, task_allowed: bool, desktop_allowed: bool) {
    let granted = task_experience_granted(task, desktop, task_allowed, desktop_allowed);
    assert(granted && task ==> task_allowed);
    let task_only = task_experience_granted(true, false, true, false);
    assert(task_only);
    let desktop_denied = task_experience_granted(true, true, true, false);
    assert(!desktop_denied); // checks task_experience_granted_rule with lifecycle_admission_client::check_task_experience_granted_rule in lifecycle_admission::task_experience_granted_rule
}
pub fn check_lifecycle_task_capacity_rule(task_count: usize, capacity: usize) {
    let available = lifecycle_task_capacity(task_count, capacity);
    assert(available ==> task_count <= capacity);
    let empty = lifecycle_task_capacity(0, 1);
    assert(empty);
    let bounded = lifecycle_task_capacity(1, 1);
    assert(!bounded); // checks lifecycle_task_capacity_rule with lifecycle_admission_client::check_lifecycle_task_capacity_rule in lifecycle_admission::lifecycle_task_capacity_rule
}
pub fn check_lifecycle_drain_result_rule() {
    let completed = lifecycle_drain_result(Some(true));
    assert(completed);
    let timeout = lifecycle_drain_result(None);
    assert(!timeout);
    let pending = lifecycle_drain_result(Some(false));
    assert(!pending); // checks lifecycle_drain_result_rule with lifecycle_admission_client::check_lifecycle_drain_result_rule in lifecycle_admission::lifecycle_drain_result_rule
}
pub fn check_image_ascii_alphanumeric_rule() {
    let letter = image_ascii_alphanumeric(b'a');
    assert(letter);
    let punctuation = image_ascii_alphanumeric(b':');
    assert(!punctuation); // checks image_ascii_alphanumeric_rule with lifecycle_admission_client::check_image_ascii_alphanumeric_rule in lifecycle_admission::image_ascii_alphanumeric_rule
}
pub fn check_immutable_image_name_rule() {
    let single = &[b'a'];
    let valid = immutable_image_name(single);
    assert(valid); // checks immutable_image_name_rule with lifecycle_admission_client::check_immutable_image_name_rule in lifecycle_admission::immutable_image_name_rule
    let repeated_slash = &[b'a', b'/', b'/', b'b'];
    let invalid = immutable_image_name(repeated_slash);
    assert(!invalid);
}

pub fn check_lifecycle_task_requirements_rule(message: bool, title: bool, desktop: bool, machine: bool) {
    let required = lifecycle_task_requirements(message, title, desktop, machine);
    assert(required.0 && !message ==> title);
    assert(required.1 && !desktop ==> machine);
    let empty = lifecycle_task_requirements(false, false, false, false);
    assert(empty == (false, false));
    let machine_only = lifecycle_task_requirements(false, false, false, true);
    assert(machine_only == (false, true));
    let title_only = lifecycle_task_requirements(false, true, false, false);
    assert(title_only == (true, false)); // checks lifecycle_task_requirements_rule with lifecycle_admission_client::check_lifecycle_task_requirements_rule in lifecycle_admission::task_policy_checks_only_required_capabilities_in_order
}
}
