//! Bind the actual account policy to Task Home and Desktop admission.

use layer2_core::{sandbox::task_experience::TaskExperiencePolicy, SubjectId};

use crate::agent_lifecycle_policy::{task_policy_admits, TaskExperienceRequest};

// formal: blocked — Read the configured account policy through its existing capability API; task_policy_admits runs lifecycle_task_requirements and task_experience_granted. | lifecycle_admission::account_policy_preserves_each_required_grant
pub fn account_task_policy_admits(
    policy: Option<&TaskExperiencePolicy>,
    subject: &SubjectId,
    request: TaskExperienceRequest,
) -> bool {
    task_policy_admits(request, |capability| {
        policy.is_some_and(|policy| policy.allows(subject, capability))
    })
}
