use cma_core_store::binding_custody::rules::*;
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_binding_fence() {
    let gone = binding_fence(0, Some(true));
    let twice = binding_fence(2, None);
    let counted = binding_fence(1, None);
    let other = binding_fence(1, Some(false));
    let held = binding_fence(1, Some(true));
    assert(gone == BindingFence::Changed && twice == BindingFence::Changed && counted == BindingFence::Counted && other == BindingFence::OtherIdentity && held == BindingFence::Held); // checks binding_fence_rule with binding_custody_client::check_binding_fence in binding_custody::a_fence_needs_the_revision_and_the_same_binding
}

pub fn check_binding_sandbox_removed(sandbox: &str, other: &str, owner: &str)
    requires sandbox@ != other@, owner@ != other@,
{
    let missing = binding_sandbox_removed(None);
    let own = RemovedSandbox { sandboxes: (sandbox, sandbox), owners: (owner, owner), status: SandboxStatus::Retired };
    let retired = binding_sandbox_removed(Some(own));
    let another = binding_sandbox_removed(Some(RemovedSandbox { sandboxes: (other, sandbox), ..own }));
    let foreign = binding_sandbox_removed(Some(RemovedSandbox { owners: (other, owner), ..own }));
    let active = binding_sandbox_removed(Some(RemovedSandbox { status: SandboxStatus::Active, ..own }));
    assert(missing && retired && !another && !foreign && !active); // checks binding_sandbox_removed_rule with binding_custody_client::check_binding_sandbox_removed in binding_custody::only_the_own_retired_sandbox_loses_its_credentials
}

pub fn check_rotation_generation() {
    let active = RotatedSandbox { status: SandboxStatus::Active, live: Some(3), retained: 5, stored: Some(3) };
    let paused = RotatedSandbox { status: SandboxStatus::Paused, live: None, retained: 5, stored: Some(5) };
    let live = rotation_generation(active);
    let kept = rotation_generation(paused);
    let none = rotation_generation(RotatedSandbox { live: None, ..active });
    let zero = rotation_generation(RotatedSandbox { live: Some(0), stored: Some(0), ..active });
    let retired = rotation_generation(RotatedSandbox { status: SandboxStatus::Retired, ..paused });
    let missing = rotation_generation(RotatedSandbox { stored: None, ..active });
    let negative = rotation_generation(RotatedSandbox { stored: Some(-3), ..active });
    let moved = rotation_generation(RotatedSandbox { stored: Some(4), ..active });
    assert(live == RotationGeneration::Captured(3) && kept == RotationGeneration::Captured(5) && none == RotationGeneration::Refused && zero == RotationGeneration::Refused && retired == RotationGeneration::Refused && missing == RotationGeneration::Unreadable && negative == RotationGeneration::Unreadable && moved == RotationGeneration::Inconsistent); // checks rotation_generation_rule with binding_custody_client::check_rotation_generation in binding_custody::a_rotation_writes_only_under_the_stored_generation
}

pub fn check_rotation_written() {
    let sandbox = rotation_written(TransitionOutcome::Applied, None);
    let both = rotation_written(TransitionOutcome::Applied, Some(1));
    let lost = rotation_written(TransitionOutcome::Applied, Some(0));
    let twice = rotation_written(TransitionOutcome::Applied, Some(2));
    let stale = rotation_written(TransitionOutcome::StaleFence, Some(1));
    let other = rotation_written(TransitionOutcome::Superseded, None);
    assert(sandbox && both && !lost && !twice && !stale && !other); // checks rotation_written_rule with binding_custody_client::check_rotation_written in binding_custody::a_rotation_stands_only_when_both_writes_applied
}

pub fn check_binding_commit_confirmed() {
    let committed = binding_commit_confirmed(&CommitResolution::<u64>::Committed);
    let retried = binding_commit_confirmed(&CommitResolution::Retry(7u64));
    let unknown = binding_commit_confirmed(&CommitResolution::Unknown(7u64));
    let failed = binding_commit_confirmed(&CommitResolution::Failed(7u64));
    assert(committed && !retried && !unknown && !failed); // checks binding_commit_confirmed_rule with binding_custody_client::check_binding_commit_confirmed in binding_custody::only_a_confirmed_binding_commit_stands
}

}
