verus! {
pub open spec fn task_experience_granted_rule(task: bool, desktop: bool, task_allowed: bool, desktop_allowed: bool, result: bool) -> bool {
    result <==> ((task ==> task_allowed) && (desktop ==> desktop_allowed))
}
pub open spec fn lifecycle_task_capacity_rule(task_count: usize, capacity: usize, result: bool) -> bool {
    result <==> (task_count < capacity)
}
pub open spec fn lifecycle_drain_result_rule(completed: Option<bool>, result: bool) -> bool {
    result <==> (completed == Some(true))
}
pub open spec fn image_ascii_alphanumeric_rule(byte: u8, result: bool) -> bool {
    result <==> image_alphanumeric(byte)
}
pub open spec fn image_alphanumeric(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
}
pub open spec fn image_name_byte(byte: u8) -> bool {
    image_alphanumeric(byte) || byte == 46 || byte == 95 || byte == 45 || byte == 47 || byte == 58
}
pub open spec fn immutable_image_name_rule(name: &[u8], result: bool) -> bool {
    result <==> (0 < name@.len() <= 2_048 && image_alphanumeric(name@[0]) && image_alphanumeric(name@[name@.len() - 1])
        && (forall|j: int| 0 <= j < name@.len() ==> image_name_byte(name@[j]))
        && (forall|j: int| 1 <= j < name@.len() ==> !(name@[j - 1] == 47 && #[trigger] name@[j] == 47)))
}

pub open spec fn lifecycle_task_requirements_rule(message: bool, title: bool, desktop: bool, machine: bool, result: (bool, bool)) -> bool {
    (!result.0 <==> !message && !title) && (!result.1 <==> !desktop && !machine)
}
}
