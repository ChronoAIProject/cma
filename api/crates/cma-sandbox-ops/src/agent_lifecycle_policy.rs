//! Apply the Task Home and Desktop admission policy in the original order.

use crate::lifecycle_admission_rules::{lifecycle_task_requirements, task_experience_granted};
use layer2_core::sandbox::task_experience::TaskExperienceCapability;

pub struct TaskExperienceRequest {
    pub initial_message: bool,
    pub title_mode: bool,
    pub desktop: bool,
    pub machine_included: bool,
}

// formal: blocked — The account policy port supplies capability grants. lifecycle_task_requirements selects the grants and task_experience_granted qualifies both. | lifecycle_admission::task_policy_checks_only_required_capabilities_in_order
pub fn task_policy_admits(
    request: TaskExperienceRequest,
    mut allows: impl FnMut(TaskExperienceCapability) -> bool,
) -> bool {
    let (task, desktop) = lifecycle_task_requirements(
        request.initial_message,
        request.title_mode,
        request.desktop,
        request.machine_included,
    );
    let task_allowed = !task || allows(TaskExperienceCapability::TaskHomeAdmission);
    let desktop_allowed =
        task_allowed && (!desktop || allows(TaskExperienceCapability::DesktopEnable));
    task_experience_granted(task, desktop, task_allowed, desktop_allowed)
}
