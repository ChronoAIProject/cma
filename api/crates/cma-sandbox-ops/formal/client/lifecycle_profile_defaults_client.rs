use cma_sandbox_domain::profiles::{PermissionLevel::*, ThinkingEffort::*};
use cma_sandbox_ops::lifecycle_profile_defaults_rules::{
    lifecycle_profile_model, lifecycle_profile_modes, LifecycleProfileModeError::*,
};
use cma_sandbox_ops::lifecycle_setup_rules::SetupBehavior::*;
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_profile_modes_rule() {
    let legacy = lifecycle_profile_modes(Legacy, None, None);
    let current = lifecycle_profile_modes(ManagedRepository, None, None);
    let overridden = lifecycle_profile_modes(RepositoryChoice, Some("minimal"), Some("guarded"));
    let rejected_reasoning = lifecycle_profile_modes(Legacy, Some("custom"), Some("other"));
    let rejected_permission = lifecycle_profile_modes(PublicRepository, Some("medium"), Some("other"));
    assert(legacy == Ok((Medium, Guarded)) && current == Ok((High, Autonomous)) && overridden == Ok((Minimal, Guarded)) && rejected_reasoning == Err(Reasoning("custom")) && rejected_permission == Err(Permission("other"))); // checks lifecycle_profile_modes_rule with lifecycle_profile_defaults_client::check_lifecycle_profile_modes_rule in lifecycle_validation::profile_modes_keep_defaults_overrides_and_first_refusal
}

pub fn check_lifecycle_profile_model_rule(explicit: &str) {
    let legacy = lifecycle_profile_model(Legacy, None);
    let current = lifecycle_profile_model(PromptRepository, None);
    let named = lifecycle_profile_model(PromptRepository, Some(explicit));
    assert(legacy.is_none() && current == Some("gpt-6") && named == Some(explicit)); // checks lifecycle_profile_model_rule with lifecycle_profile_defaults_client::check_lifecycle_profile_model_rule in lifecycle_validation::profile_model_only_defaults_for_current_requests
}

}
