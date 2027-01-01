use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use cma_sandbox_domain::runtime_binding::{runtime_binding_validation_rule, RuntimeBinding};
use cma_sandbox_domain::sandbox::suspended_runtime::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::SandboxModelError;
use cma_types::clock::checked::timestamp;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_suspended_runtime_custody(binding: &RuntimeBinding, bound_at: &str)
    requires
        runtime_binding_validation_rule(binding, bound_at, true),
        binding.provision_generation == Some(1),
{
    let home = &();
    let absent = check_suspended_runtime(
        None, true, 0, Some((false, home)),
        |_: &()| -> (attached: bool) ensures !attached { false }, SandboxStatus::Active,
    );
    let retained = check_suspended_runtime(
        Some(binding), false, 1, Some((false, home)),
        |_: &()| -> (attached: bool) ensures attached { true }, SandboxStatus::Paused,
    );
    let dual = check_suspended_runtime(
        Some(binding), true, 1, Some((false, home)),
        |_: &()| -> (attached: bool) ensures attached { true }, SandboxStatus::Paused,
    );
    let unattached = check_suspended_runtime(
        Some(binding), false, 1, Some((false, home)),
        |_: &()| -> (attached: bool) ensures !attached { false }, SandboxStatus::Paused,
    );
    let released = check_suspended_runtime(
        Some(binding), false, 1, Some((true, home)),
        |_: &()| -> (attached: bool) ensures attached { true }, SandboxStatus::Paused,
    );
    let ghost refused = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle.execution",
    });
    assert(absent is Ok && retained is Ok && dual == refused && unattached == refused && released == refused); // checks suspended_runtime_rule with suspended_runtime_client::check_suspended_runtime_custody in suspended_runtime::suspended_runtime_requires_exclusive_binding_and_retained_home
}

pub fn check_resumed_binding_custody(previous: &RuntimeBinding, next: &RuntimeBinding, foreign: &RuntimeBinding)
    requires
        next.runtime_id@ == previous.runtime_id@,
        foreign.runtime_id@ != previous.runtime_id@,
        next.runtime_version@ != previous.runtime_version@,
        next.provision_generation == Some(2),
        previous.provision_generation == Some(1),
        next.boot_id is Some,
        previous.boot_id is Some,
        next.boot_id->0@ != previous.boot_id->0@,
{
    let admitted_version = next.runtime_version.as_str();
    let admitted = || -> (selected: Option<&str>) ensures selected == Some(admitted_version) { Some(admitted_version) };
    let ordinary = || -> (selected: Option<&str>) ensures selected == None { None };
    assert(admitted.ensures((), Some(admitted_version)));
    assert(ordinary.ensures((), None));
    let absent = check_resumed_binding(None, next, ordinary);
    let retained = check_resumed_binding(Some(previous), next, admitted);
    let wrong_handle = check_resumed_binding(Some(previous), foreign, ordinary);
    let no_update = check_resumed_binding(Some(previous), next, ordinary);
    let stale = check_resumed_binding(Some(previous), previous, ordinary);
    let ghost refused = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle.execution",
    });
    assert(absent is Ok && retained is Ok && wrong_handle == refused && no_update == refused && stale == refused); // checks resumed_binding_rule with suspended_runtime_client::check_resumed_binding_custody in suspended_runtime::resumed_runtime_preserves_handle_and_admitted_image_and_advances_process
}

pub fn check_suspension_publication_custody(
    active: &ActiveOpLease, at_deadline: &ActiveOpLease, at: &str, holder: &str, seconds: u64,
)
    requires
        timestamp(at.spec_bytes(), Some(seconds)),
        lease_facts(active).1 is PauseSandbox,
        lease_facts(active).7 is Executing,
        lease_facts(active).4 == holder@,
        lease_facts(active).2 == 7,
        (seconds as int) * 1_000 < lease_facts(active).5,
        (seconds as int) * 1_000 < lease_facts(active).6,
        lease_facts(at_deadline).1 is PauseSandbox,
        lease_facts(at_deadline).7 is Executing,
        lease_facts(at_deadline).4 == holder@,
        lease_facts(at_deadline).2 == 7,
        (seconds as int) * 1_000 < lease_facts(at_deadline).5,
        (seconds as int) * 1_000 == lease_facts(at_deadline).6,
{
    let live = check_suspension_publication(SandboxStatus::Pausing, true, true, Some(active), holder, 7, at);
    let deadline = check_suspension_publication(SandboxStatus::Pausing, true, true, Some(at_deadline), holder, 7, at);
    let stale = check_suspension_publication(SandboxStatus::Pausing, true, true, Some(active), holder, 6, at);
    let absent = check_suspension_publication(SandboxStatus::Pausing, true, true, None, holder, 7, at);
    let ghost refused = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue {
        field: "sandbox.lifecycle.execution",
    });
    assert(live is Ok && deadline == refused && stale == refused && absent == refused); // checks suspension_publication_rule with suspended_runtime_client::check_suspension_publication_custody in suspended_runtime::suspension_publication_requires_live_pause_custody_and_keeps_exact_runtime
}

} // verus!
