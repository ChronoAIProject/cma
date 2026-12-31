use cma_core_store::agent_lifecycle_task::rules::{uses_repository_profile, LifecycleBehavior};
use vstd::prelude::*;

verus! {
    pub fn only_a_legacy_task_has_no_profile() {
        let prompt = uses_repository_profile(LifecycleBehavior::PromptRepository);
        let managed = uses_repository_profile(LifecycleBehavior::ManagedRepository);
        let choice = uses_repository_profile(LifecycleBehavior::RepositoryChoice);
        let public = uses_repository_profile(LifecycleBehavior::PublicRepository);
        let legacy = uses_repository_profile(LifecycleBehavior::Legacy);
        assert(prompt && managed && choice && public && !legacy); // checks repository_profile_rule with agent_lifecycle_task_client::only_a_legacy_task_has_no_profile in repository_failure::only_a_legacy_task_has_no_profile
    }
}
